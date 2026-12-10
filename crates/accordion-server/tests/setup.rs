//! Claims the setup wizard and creates the owner over HTTP, or restores a
//! backup instead. The restore test runs the real restic program. Set
//! `ACCORDION_RESTIC` to its path, or put it on `PATH`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use accordion_core::backup::{self, Backup, Place};
use accordion_core::db::Database;
use accordion_core::identity::{Identity, NewUser};
use accordion_core::storage::Storage;
use accordion_core::time_zone::TimeZones;
use accordion_gateway::Peer;
use accordion_gateway::certificates::{Authority, Settings};
use accordion_server::server_name::ServerNames;
use accordion_server::setup::{self, SETUP_CODE_FILE, Setup, SetupOptions};
use accordion_server::{AppState, Site, router};
use accordion_types::Role;
use axum::Router;
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn start(open_window: bool) -> (tempfile::TempDir, Arc<Setup>, Identity, ServerNames) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("accordion.db")).unwrap();
    let identity = Identity::new(db.clone()).await.unwrap();
    let server_names = ServerNames::open(db.clone()).await.unwrap();
    let time_zones = TimeZones::open(db).await.unwrap();
    let (setup, _) = Setup::start(SetupOptions {
        data_dir: dir.path().to_owned(),
        gateway_dir: dir.path().join("gateway"),
        authority: Authority::LetsEncryptStaging,
        https_port: 443,
        open_window,
        address: None,
        backup: None,
        server_names: server_names.clone(),
        time_zones,
    })
    .unwrap();
    (dir, setup, identity, server_names)
}

fn wizard(setup: &Arc<Setup>, client: &str) -> Router {
    let peer = Peer {
        local: "192.168.1.20:80".parse().unwrap(),
        remote: format!("{client}:50000").parse().unwrap(),
    };
    setup::wizard_router(Arc::clone(setup)).layer(MockConnectInfo(peer))
}

async fn call(
    app: &Router,
    method: &str,
    host: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, host)
        .header(header::CONTENT_TYPE, "application/json")
        .body(if method == "GET" {
            Body::empty()
        } else {
            Body::from(body.to_string())
        })
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Like `call`, for whoever claimed the wizard with `token`.
async fn call_claimed(
    app: &Router,
    method: &str,
    path: &str,
    token: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "accordion.local")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(if method == "GET" {
            Body::empty()
        } else {
            Body::from(body.to_string())
        })
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn code(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join(SETUP_CODE_FILE)).unwrap()
}

fn restic() -> PathBuf {
    if let Some(path) = std::env::var_os("ACCORDION_RESTIC") {
        return path.into();
    }
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join("restic"))
                .find(|path| path.is_file())
        })
        .expect("These tests run restic. Install restic 0.19.1, or set ACCORDION_RESTIC.")
}

/// Sets up a server with an owner and a name, and backs it up to `folder`.
/// Returns the recovery key.
async fn back_up_a_server(folder: &Path) -> String {
    let data = tempfile::tempdir().unwrap();
    let db = Database::open(&data.path().join("accordion.db")).unwrap();
    let identity = Identity::new(db.clone()).await.unwrap();
    identity
        .create_user(NewUser {
            username: "alex".into(),
            display_name: "Alex Kim".into(),
            role: Role::Owner,
            password: "correct horse".into(),
        })
        .await
        .unwrap();
    Settings {
        name: "accordion.example.com".parse().unwrap(),
        provider: "desec".parse().unwrap(),
        token: "token".into(),
        authority: Authority::LetsEncryptStaging,
    }
    .save(&data.path().join("gateway"))
    .unwrap();
    let storage = Storage::open(db.clone(), identity, &data.path().join("storage"))
        .await
        .unwrap();
    let backup = Backup::open(db, storage, data.path(), restic())
        .await
        .unwrap();
    let key = backup.create_recovery_key().await.unwrap();
    backup
        .add_target("USB disk", &Place::Folder(folder.to_owned()))
        .await
        .unwrap();
    backup.back_up().await.unwrap();
    key.grouped()
}

#[tokio::test]
async fn the_wizard_answers_only_the_home_network_by_its_own_names() {
    let (_dir, setup, _, _) = start(false).await;
    let home = wizard(&setup, "192.168.1.30");
    for (host, expected) in [
        ("accordion.local", StatusCode::OK),
        ("192.168.1.20", StatusCode::OK),
        ("evil.example", StatusCode::MISDIRECTED_REQUEST),
    ] {
        let (status, _) = call(&home, "GET", host, "/api/setup", Value::Null).await;
        assert_eq!(status, expected, "{host}");
    }

    let outside = wizard(&setup, "203.0.113.5");
    let (status, _) = call(
        &outside,
        "GET",
        "accordion.local",
        "/api/setup",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_wizard_sends_its_page_and_what_the_page_loads() {
    let (_dir, setup, _, _) = start(false).await;
    let app = wizard(&setup, "192.168.1.30");
    for path in ["/", "/wizard.js", "/setup.css", "/favicon.svg"] {
        let (status, _) = call(&app, "GET", "accordion.local", path, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn claiming_needs_the_code_and_unlocks_progress() {
    let (dir, setup, _, _) = start(false).await;
    let app = wizard(&setup, "192.168.1.30");

    let (status, body) = call(&app, "GET", "accordion.local", "/api/setup", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "code_needed": true }));

    let (status, _) = call(
        &app,
        "POST",
        "accordion.local",
        "/api/setup/claim",
        json!({ "code": "wrong" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = call(
        &app,
        "POST",
        "accordion.local",
        "/api/setup/claim",
        json!({ "code": code(&dir) }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let token = body["token"].as_str().unwrap().to_owned();

    let request = Request::get("/api/setup")
        .header(header::HOST, "accordion.local")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["progress"], json!({ "state": "not_started" }));

    // The name step needs a claim, checks the name, and keeps it for the
    // pages after it.
    let (status, _) = call(
        &app,
        "POST",
        "accordion.local",
        "/api/setup/server-name",
        json!({ "name": "Riverside" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call_claimed(
        &app,
        "POST",
        "/api/setup/server-name",
        &token,
        json!({ "name": "  " }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call_claimed(
        &app,
        "POST",
        "/api/setup/server-name",
        &token,
        json!({ "name": " Riverside " }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = call_claimed(&app, "GET", "/api/setup", &token, Value::Null).await;
    assert_eq!(body["server_name"], "Riverside");
    // No time zone came with the name, so the computer's is still in use,
    // and the page has it to start from.
    assert_eq!(body["time_zone_chosen"], false);
    assert!(body["time_zone"].is_string());
    let (_, body) = call(&app, "GET", "accordion.local", "/api/setup", Value::Null).await;
    assert_eq!(body.get("server_name"), None);
    assert_eq!(body.get("time_zone"), None);

    // The same step takes the time zone. One Accordion doesn't know keeps
    // the name as it was too.
    let (status, body) = call_claimed(
        &app,
        "POST",
        "/api/setup/server-name",
        &token,
        json!({ "name": "Hillside", "time_zone": "Mars/Olympus_Mons" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"],
        "Accordion doesn't know the time zone Mars/Olympus_Mons. Choose one from the list."
    );
    let (_, body) = call_claimed(&app, "GET", "/api/setup", &token, Value::Null).await;
    assert_eq!(body["server_name"], "Riverside");
    assert_eq!(body["time_zone_chosen"], false);
    let (status, _) = call_claimed(
        &app,
        "POST",
        "/api/setup/server-name",
        &token,
        json!({ "name": "Riverside", "time_zone": "Australia/Perth" }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = call_claimed(&app, "GET", "/api/setup", &token, Value::Null).await;
    assert_eq!(body["time_zone"], "Australia/Perth");
    assert_eq!(body["time_zone_chosen"], true);

    // The address step needs a claim, and checks the address before going
    // online.
    let (status, _) = call(
        &app,
        "POST",
        "accordion.local",
        "/api/setup/address",
        json!({ "address": "accordion.example.com", "provider": "desec", "token": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call_claimed(
        &app,
        "POST",
        "/api/setup/address",
        &token,
        json!({ "address": "accordion", "provider": "desec", "token": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_owner_step_creates_one_owner_and_signs_them_in() {
    let (dir, setup, identity, server_names) = start(false).await;
    server_names.set("Riverside".into()).await.unwrap();
    let site = Site::named("accordion.example.com".parse().unwrap(), 443);
    let app = router(
        AppState {
            identity: identity.clone(),
            setup: Some(setup),
            health: Default::default(),
            admin_access: Default::default(),
            modules: Default::default(),
            backup: None,
            storage: None,
            updates: None,
            switches: None,
            events: None,
            live: None,
            remote: None,
            link_sharing: None,
            thumbnails: None,
            web: None,
            takeout: None,
            server_name: Some(server_names),
            time_zones: None,
            texts: None,
        },
        &site,
    )
    .layer(MockConnectInfo(Peer {
        local: "192.168.1.20:443".parse().unwrap(),
        remote: "192.168.1.30:50000".parse().unwrap(),
    }));
    let host = "accordion.example.com";
    let owner = |code: String| {
        json!({
            "code": code,
            "username": "alex",
            "display_name": "Alex Kim",
            "password": "correct horse",
        })
    };

    let (status, body) = call(&app, "GET", host, "/api/setup", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({ "owner_needed": true, "code_needed": true, "server_name": "Riverside" })
    );

    let (status, _) = call(
        &app,
        "POST",
        host,
        "/api/setup/owner",
        owner("wrong".into()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let request = Request::post("/api/setup/owner")
        .header(header::HOST, host)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(owner(code(&dir)).to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert!(
        response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .starts_with("__Host-accordion-session=acs_")
    );
    assert!(identity.has_owner().await.unwrap());
    assert!(!dir.path().join(SETUP_CODE_FILE).exists());
    // The owner sees the welcome next, with the server's name.
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let session: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(session["server_name"], "Riverside");
    assert_eq!(session["welcome"], true);

    let (status, body) = call(&app, "GET", host, "/api/setup", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["owner_needed"], false);
    let (status, _) = call(&app, "POST", host, "/api/setup/owner", owner(String::new())).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn the_pages_load_nothing_from_other_sites() {
    let (_dir, setup, _, _) = start(false).await;
    let app = wizard(&setup, "192.168.1.30");
    let response = app
        .oneshot(
            Request::get("/")
                .header(header::HOST, "accordion.local")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let policy = response.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    assert!(policy.starts_with("default-src 'none'; script-src 'self'"));
}

#[tokio::test]
async fn the_wizard_restores_a_backup_and_starts_again() {
    let disk = tempfile::tempdir().unwrap();
    let usb = disk.path().join("accordion-backups");
    let key = back_up_a_server(&usb).await;

    // The new server's services keep their database apart from its data
    // folder, which the restore fills. The real server starts again before
    // it opens restored data, so nothing is open when the restore moves in.
    let data = tempfile::tempdir().unwrap();
    let services = tempfile::tempdir().unwrap();
    let db = Database::open(&services.path().join("accordion.db")).unwrap();
    let identity = Identity::new(db.clone()).await.unwrap();
    let storage = Storage::open(db.clone(), identity, &services.path().join("storage"))
        .await
        .unwrap();
    let backup = Backup::open(db, storage, data.path(), restic())
        .await
        .unwrap();
    let (setup, _) = Setup::start(SetupOptions {
        data_dir: data.path().to_owned(),
        gateway_dir: data.path().join("gateway"),
        authority: Authority::LetsEncryptStaging,
        https_port: 443,
        open_window: false,
        address: None,
        backup: Some(backup),
        server_names: ServerNames::open(Database::open(&services.path().join("names.db")).unwrap())
            .await
            .unwrap(),
        time_zones: TimeZones::open(Database::open(&services.path().join("zones.db")).unwrap())
            .await
            .unwrap(),
    })
    .unwrap();
    let app = wizard(&setup, "192.168.1.30");

    // Restoring needs a claim.
    let find = json!({ "kind": "folder", "path": usb, "recovery_key": key });
    let (status, _) = call(
        &app,
        "POST",
        "accordion.local",
        "/api/setup/restore/find",
        find.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, body) = call(
        &app,
        "POST",
        "accordion.local",
        "/api/setup/claim",
        json!({ "code": std::fs::read_to_string(data.path().join(SETUP_CODE_FILE)).unwrap() }),
    )
    .await;
    let token = body["token"].as_str().unwrap().to_owned();
    let (_, body) = call_claimed(&app, "GET", "/api/setup", &token, Value::Null).await;
    assert_eq!(body["restore"], json!({ "state": "not_started" }));

    // The key to add before restoring over SFTP, only for whoever claimed
    // the wizard.
    let (status, _) = call(
        &app,
        "GET",
        "accordion.local",
        "/api/setup/restore/ssh-key",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = call_claimed(
        &app,
        "GET",
        "/api/setup/restore/ssh-key",
        &token,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["public_key"]
            .as_str()
            .unwrap()
            .starts_with("ssh-ed25519 "),
        "{body}"
    );

    let wrong = json!({ "kind": "folder", "path": usb, "recovery_key": "abcde fghij klmno pqrst uvwxy zabcd" });
    let (status, body) = call_claimed(&app, "POST", "/api/setup/restore/find", &token, wrong).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"].as_str().unwrap().contains("doesn't open"),
        "{body}"
    );

    let (status, body) = call_claimed(&app, "POST", "/api/setup/restore/find", &token, find).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let snapshots = body["snapshots"].as_array().unwrap();
    assert_eq!(snapshots.len(), 1);
    assert!(snapshots[0]["time"].as_u64().unwrap() > 0);
    let snapshot = snapshots[0]["id"].as_str().unwrap().to_owned();

    let mut restored = setup.restored();
    let (status, _) = call_claimed(
        &app,
        "POST",
        "/api/setup/restore",
        &token,
        json!({ "kind": "folder", "path": usb, "recovery_key": key, "snapshot": snapshot }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let mut done = Value::Null;
    for _ in 0..600 {
        let (_, body) = call_claimed(&app, "GET", "/api/setup", &token, Value::Null).await;
        if body["restore"]["state"] != "working" {
            done = body["restore"].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        done,
        json!({ "state": "done", "url": "https://accordion.example.com" })
    );

    // Nothing else starts once the restore is done.
    let (status, _) = call_claimed(
        &app,
        "POST",
        "/api/setup/address",
        &token,
        json!({ "address": "other.example.com", "provider": "desec", "token": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call_claimed(
        &app,
        "POST",
        "/api/setup/server-name",
        &token,
        json!({ "name": "Elsewhere" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The server starts again, and moves the restored data into place.
    tokio::time::timeout(
        Duration::from_secs(30),
        restored.wait_for(|&restored| restored),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(backup::apply_restore(data.path()).unwrap());
    let db = Database::open(&data.path().join("accordion.db")).unwrap();
    let identity = Identity::new(db).await.unwrap();
    assert!(identity.has_owner().await.unwrap());
    let settings = Settings::load(&data.path().join("gateway"))
        .unwrap()
        .unwrap();
    assert_eq!(settings.name.to_string(), "accordion.example.com");
}
