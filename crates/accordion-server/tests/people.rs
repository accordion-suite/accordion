//! Manages the people on a server over HTTP, the way the people, welcome,
//! and account pages do.

use accordion_core::db::Database;
use accordion_core::events::Events;
use accordion_core::identity::{AppPasswordUse, AuthMethod, Client, Identity, NewUser};
use accordion_core::storage::Storage;
use accordion_gateway::Peer;
use accordion_server::health::Health;
use accordion_server::network::AdminAccess;
use accordion_server::server_name::ServerNames;
use accordion_server::{AppState, Site, router};
use accordion_types::Role;
use axum::Router;
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const HOST: &str = "accordion.example.com";
const ORIGIN: &str = "https://accordion.example.com";

struct Server {
    data: tempfile::TempDir,
    identity: Identity,
    storage: Storage,
    app: Router,
    away: Router,
    owner: String,
}

/// Starts a server with an owner, signed in from the home network.
async fn start() -> Server {
    let data = tempfile::tempdir().unwrap();
    let db = Database::open(&data.path().join("accordion.db")).unwrap();
    let identity = Identity::new(db.clone()).await.unwrap();
    let storage = Storage::open(db.clone(), identity.clone(), &data.path().join("storage"))
        .await
        .unwrap();
    // Without its programs, it keeps its settings but makes nothing.
    let events = Events::open(db.clone()).await.unwrap();
    let server_names = ServerNames::open(db.clone()).await.unwrap();
    let time_zones = accordion_core::time_zone::TimeZones::open(db.clone())
        .await
        .unwrap();
    let thumbnails = accordion_core::thumbnails::Thumbnails::open(
        db.clone(),
        storage.clone(),
        data.path(),
        accordion_core::thumbnails::Tools::installed("/nonexistent/accordion"),
    )
    .await
    .unwrap();
    // Without Tesseract, whether or not this computer has it, so the OCR
    // test sees the same server everywhere.
    let mut text_tools = accordion_core::texts::Tools::installed("/nonexistent/accordion");
    text_tools.tesseract = "/nonexistent/tesseract".into();
    let texts = accordion_core::texts::Texts::open(
        db,
        storage.clone(),
        thumbnails.clone(),
        data.path(),
        text_tools,
    )
    .await
    .unwrap();
    let alex = identity
        .create_user(NewUser {
            username: "alex".into(),
            display_name: "Alex Kim".into(),
            role: Role::Owner,
            password: "correct horse".into(),
        })
        .await
        .unwrap();
    let app = router(
        AppState {
            identity: identity.clone(),
            setup: None,
            health: Health::default(),
            admin_access: AdminAccess::HomeNetwork,
            modules: Default::default(),
            backup: None,
            storage: Some(storage.clone()),
            updates: None,
            switches: None,
            events: Some(events),
            live: None,
            remote: None,
            link_sharing: None,
            thumbnails: Some(thumbnails),
            web: None,
            takeout: None,
            server_name: Some(server_names),
            time_zones: Some(time_zones),
            texts: Some(texts),
        },
        &Site::named(HOST.parse().unwrap(), 443),
    );
    let from = |client: &str| {
        MockConnectInfo(Peer {
            local: "192.168.1.20:443".parse().unwrap(),
            remote: format!("{client}:50000").parse().unwrap(),
        })
    };
    let server = Server {
        data,
        storage,
        away: app.clone().layer(from("203.0.113.5")),
        app: app.layer(from("192.168.1.30")),
        identity,
        owner: String::new(),
    };
    let owner = server.session_for(alex.id).await;
    Server { owner, ..server }
}

impl Server {
    async fn session_for(&self, id: accordion_types::UserId) -> String {
        let (token, _) = self
            .identity
            .create_session(id, Client::Browser, "Test", AuthMethod::Password)
            .await
            .unwrap();
        token.as_str().to_owned()
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        send(&self.app, method, path, token, body).await
    }

    /// Adds someone as `by`, has them set their password from the link, and
    /// returns a session for them.
    async fn add(&self, by: &str, username: &str, role: &str) -> String {
        let (status, link) = self
            .send(
                "POST",
                "/api/people",
                Some(by),
                Some(json!({ "username": username, "display_name": username, "role": role })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{link}");
        let (status, _) = self
            .send(
                "POST",
                "/api/welcome",
                None,
                Some(json!({ "token": link["token"], "password": "battery staple" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let user = self
            .identity
            .user_by_username(username)
            .await
            .unwrap()
            .unwrap();
        self.session_for(user.id).await
    }

    async fn user_id(&self, username: &str) -> accordion_types::UserId {
        let user = self
            .identity
            .user_by_username(username)
            .await
            .unwrap()
            .unwrap();
        user.id
    }

    async fn id_of(&self, username: &str) -> String {
        self.user_id(username).await.to_string()
    }

    async fn signed_in(&self, token: &str) -> bool {
        self.send("GET", "/api/session", Some(token), None).await.0 == StatusCode::OK
    }
}

async fn send(
    app: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let request = request
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn error(body: &Value) -> &str {
    body["error"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn new_people_set_their_own_password_from_a_link() {
    let server = start().await;
    let (status, link) = server
        .send(
            "POST",
            "/api/people",
            Some(&server.owner),
            Some(json!({ "username": "Sam", "display_name": "Sam Lee", "role": "user" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(link["purpose"], "new_account");
    let token = link["token"].as_str().unwrap().to_owned();

    let (status, people) = server
        .send("GET", "/api/people", Some(&server.owner), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(people["can_add_admins"], true);
    assert_eq!(people["can_set_storage_limits"], true);
    let sam = &people["people"][1];
    assert_eq!(
        (&sam["username"], &sam["state"], &sam["can_manage"]),
        (&json!("sam"), &json!("waiting"), &json!(true))
    );
    assert_eq!(sam["password_link"]["purpose"], "new_account");
    // The owner can't change their own account here.
    assert_eq!(people["people"][0]["can_manage"], false);

    // The welcome page needs no sign-in, and works from anywhere.
    let (status, found) = send(
        &server.away,
        "POST",
        "/api/welcome/check",
        None,
        Some(json!({ "token": token })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        found,
        json!({ "username": "sam", "display_name": "Sam Lee", "purpose": "new_account" })
    );
    let (status, body) = server
        .send(
            "POST",
            "/api/welcome",
            None,
            Some(json!({ "token": token, "password": "short" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error(&body).contains("at least 8"));
    let (status, body) = server
        .send(
            "POST",
            "/api/welcome",
            None,
            Some(json!({ "token": token, "password": "battery staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["user"]["username"], "sam");

    // Signed in, and the password works from the sign-in page too.
    let (status, _) = server
        .send(
            "POST",
            "/api/session",
            None,
            Some(json!({ "username": "sam", "password": "battery staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    for path in ["/api/welcome/check", "/api/welcome"] {
        let (status, body) = server
            .send(
                "POST",
                path,
                None,
                Some(json!({ "token": token, "password": "battery staple" })),
            )
            .await;
        assert_eq!(status, StatusCode::GONE, "{path}");
        assert!(error(&body).contains("expired or was already used"));
    }
}

#[tokio::test]
async fn admins_manage_standard_accounts_and_only_the_owner_manages_admins() {
    let server = start().await;
    let admin = server.add(&server.owner, "jo", "admin").await;
    let sam = server.add(&admin, "sam", "user").await;
    let owner_id = server.id_of("alex").await;
    let jo_id = server.id_of("jo").await;
    let sam_id = server.id_of("sam").await;

    let (_, people) = server.send("GET", "/api/people", Some(&admin), None).await;
    assert_eq!(people["can_add_admins"], false);
    assert_eq!(people["can_set_storage_limits"], false);
    let manageable: Vec<_> = people["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["username"].as_str().unwrap(),
                p["can_manage"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(manageable, [("alex", false), ("jo", false), ("sam", true)]);

    let (status, body) = server
        .send(
            "POST",
            "/api/people",
            Some(&admin),
            Some(json!({ "username": "kim", "display_name": "Kim", "role": "admin" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(error(&body).contains("Only the owner"));
    for path in [
        format!("/api/people/{owner_id}/password-link"),
        format!("/api/people/{owner_id}/turn-off"),
        format!("/api/people/{jo_id}/turn-off"),
    ] {
        let (status, _) = server
            .send("POST", &path, Some(&admin), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let (status, _) = server
        .send(
            "PUT",
            &format!("/api/people/{sam_id}/role"),
            Some(&admin),
            Some(json!({ "role": "admin" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A reset signs Sam out everywhere until the new link is used.
    let (status, link) = server
        .send(
            "POST",
            &format!("/api/people/{sam_id}/password-link"),
            Some(&admin),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(link["purpose"], "reset");
    assert!(!server.signed_in(&sam).await);
    let (status, _) = server
        .send(
            "POST",
            "/api/session",
            None,
            Some(json!({ "username": "sam", "password": "battery staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = server
        .send(
            "POST",
            "/api/welcome",
            None,
            Some(json!({ "token": link["token"], "password": "new staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Turning Sam off signs them out, and their password stops working.
    let sam = server.session_for(server.user_id("sam").await).await;
    let (status, _) = server
        .send(
            "POST",
            &format!("/api/people/{sam_id}/turn-off"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!server.signed_in(&sam).await);
    let (status, body) = server
        .send(
            "POST",
            "/api/session",
            None,
            Some(json!({ "username": "sam", "password": "new staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(error(&body).contains("turned off"));
    let (_, people) = server.send("GET", "/api/people", Some(&admin), None).await;
    assert_eq!(people["people"][2]["state"], "turned_off");
    let (status, _) = server
        .send(
            "POST",
            &format!("/api/people/{sam_id}/turn-on"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server
        .send(
            "POST",
            "/api/session",
            None,
            Some(json!({ "username": "sam", "password": "new staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // The owner manages admins, but not their own account.
    let (status, _) = server
        .send(
            "PUT",
            &format!("/api/people/{jo_id}/role"),
            Some(&server.owner),
            Some(json!({ "role": "user" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        server
            .identity
            .user_by_username("jo")
            .await
            .unwrap()
            .unwrap()
            .role,
        Role::User
    );
    let (status, body) = server
        .send(
            "POST",
            &format!("/api/people/{owner_id}/turn-off"),
            Some(&server.owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(error(&body).contains("your own account"));
    // Jo is a standard account now, so the page is closed to them.
    let (status, _) = server.send("GET", "/api/people", Some(&admin), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn only_admins_at_home_manage_people() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let (status, body) = server.send("GET", "/api/people", Some(&sam), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(error(&body).contains("Only admins"));
    let (status, _) = server
        .send(
            "POST",
            "/api/people",
            Some(&sam),
            Some(json!({ "username": "kim", "display_name": "Kim", "role": "user" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(
        &server.away,
        "GET",
        "/api/people",
        Some(&server.owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&server.away, "GET", "/welcome", None, None).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = server
        .send(
            "POST",
            "/api/people",
            Some(&server.owner),
            Some(json!({ "username": "Sam", "display_name": "Sam Again", "role": "user" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error(&body).contains("already taken"));
    let (status, _) = server
        .send(
            "POST",
            "/api/people",
            Some(&server.owner),
            Some(json!({ "username": "kim", "display_name": "Kim", "role": "owner" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn people_change_their_own_password() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let other_browser = server.session_for(server.user_id("sam").await).await;

    let (status, body) = server
        .send(
            "POST",
            "/api/account/password",
            Some(&sam),
            Some(json!({ "current_password": "wrong horse", "new_password": "new staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error(&body).contains("current password isn't right"));
    let (status, _) = server
        .send(
            "POST",
            "/api/account/password",
            Some(&sam),
            Some(json!({ "current_password": "battery staple", "new_password": "new staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(server.signed_in(&sam).await);
    assert!(!server.signed_in(&other_browser).await);
    let (status, _) = server
        .send(
            "POST",
            "/api/session",
            None,
            Some(json!({ "username": "sam", "password": "new staple" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_reset_can_disconnect_every_device() {
    let server = start().await;
    server.add(&server.owner, "sam", "user").await;
    let sam = server.user_id("sam").await;
    let (secret, _) = server
        .identity
        .create_app_password(sam, AppPasswordUse::Dav, "Laptop")
        .await
        .unwrap();
    let connected = async || {
        server
            .identity
            .check_app_password("sam", secret.as_str(), AppPasswordUse::Dav)
            .await
            .unwrap()
            .is_some()
    };
    let path = format!("/api/people/{sam}/password-link");

    let (status, _) = server
        .send("POST", &path, Some(&server.owner), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(connected().await, "a reset keeps devices connected");

    let (status, link) = server
        .send(
            "POST",
            &path,
            Some(&server.owner),
            Some(json!({ "delete_app_passwords": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(link["purpose"], "reset");
    assert!(!connected().await, "the app password was deleted");
}

impl Server {
    async fn sign_in(&self, username: &str, password: &str) -> StatusCode {
        self.send(
            "POST",
            "/api/session",
            None,
            Some(json!({ "username": username, "password": password })),
        )
        .await
        .0
    }

    /// Gives `username` a file in their top folder.
    async fn give_file(&self, username: &str, name: &str) {
        let top = self
            .storage
            .top_folder(self.user_id(username).await)
            .await
            .unwrap();
        self.storage
            .write_file(top, name, &b"contents"[..])
            .await
            .unwrap();
    }

    /// The names in `username`'s top folder.
    async fn top_names(&self, username: &str) -> Vec<String> {
        let top = self
            .storage
            .top_folder(self.user_id(username).await)
            .await
            .unwrap();
        let children = self.storage.children(top).await.unwrap();
        children.into_iter().map(|item| item.name).collect()
    }
}

#[tokio::test]
async fn admins_rename_people() {
    let server = start().await;
    let admin = server.add(&server.owner, "jo", "admin").await;
    server.add(&admin, "sam", "user").await;
    let sam_id = server.id_of("sam").await;
    let jo_id = server.id_of("jo").await;
    let owner_id = server.id_of("alex").await;
    server.give_file("sam", "notes.txt").await;
    let rename = |id: &str| format!("/api/people/{id}/name");

    let (status, _) = server
        .send(
            "PUT",
            &rename(&sam_id),
            Some(&admin),
            Some(json!({ "username": "Samuel", "display_name": "Samuel Lee" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let sam = server
        .identity
        .user_by_username("samuel")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sam.display_name, "Samuel Lee");
    assert_eq!(
        server.sign_in("samuel", "battery staple").await,
        StatusCode::OK
    );
    assert_eq!(
        server.sign_in("sam", "battery staple").await,
        StatusCode::UNAUTHORIZED
    );
    // Their folder in the plain view follows the new username.
    let view = server.data.path().join("storage/files");
    assert!(view.join("samuel/My Drive/notes.txt").exists());
    assert!(!view.join("sam").exists());

    let (status, body) = server
        .send(
            "PUT",
            &rename(&sam_id),
            Some(&admin),
            Some(json!({ "username": "jo", "display_name": "Sam" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error(&body).contains("already taken"));
    // The same rules as the page's other changes: admins can't rename an
    // admin or the owner, and nobody renames themselves here.
    for (id, by) in [
        (&jo_id, &admin),
        (&owner_id, &admin),
        (&owner_id, &server.owner),
    ] {
        let (status, _) = server
            .send(
                "PUT",
                &rename(id),
                Some(by),
                Some(json!({ "username": "new", "display_name": "New" })),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{id}");
    }
    let (status, _) = server
        .send(
            "PUT",
            &rename(&jo_id),
            Some(&server.owner),
            Some(json!({ "username": "jo", "display_name": "Jo Park" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn deleting_someone_can_give_their_files_to_someone_else() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let sam_id = server.id_of("sam").await;
    server.give_file("sam", "notes.txt").await;
    let path = format!("/api/people/{sam_id}");
    let owner_id = server.id_of("alex").await;

    // Nothing happens without the username typed, or a choice about the files.
    let (status, body) = server
        .send(
            "DELETE",
            &path,
            Some(&server.owner),
            Some(json!({ "username": "kim", "files": { "give_to": owner_id } })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        error(&body).contains("type sam's username exactly: sam"),
        "{body}"
    );
    let (status, _) = server
        .send(
            "DELETE",
            &path,
            Some(&server.owner),
            Some(json!({ "username": "sam" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(server.signed_in(&sam).await);

    let (status, body) = server
        .send(
            "DELETE",
            &path,
            Some(&server.owner),
            Some(json!({ "username": " Sam ", "files": { "give_to": owner_id } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["folder"], "sam's files");
    assert!(!server.signed_in(&sam).await);
    assert_eq!(server.identity.user_by_username("sam").await.unwrap(), None);
    assert_eq!(server.top_names("alex").await, ["sam's files"]);
    let (_, people) = server
        .send("GET", "/api/people", Some(&server.owner), None)
        .await;
    assert_eq!(people["people"].as_array().unwrap().len(), 1);
    assert_eq!(
        server.sign_in("sam", "battery staple").await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn deleting_someone_can_delete_their_files() {
    let server = start().await;
    server.add(&server.owner, "sam", "user").await;
    let sam = server.user_id("sam").await;
    server.give_file("sam", "notes.txt").await;
    let top = server.storage.top_folder(sam).await.unwrap();

    let (status, body) = server
        .send(
            "DELETE",
            &format!("/api/people/{sam}"),
            Some(&server.owner),
            Some(json!({ "username": "sam", "files": "delete" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["folder"], Value::Null);
    assert_eq!(server.storage.item(top).await.unwrap(), None);
    assert!(server.top_names("alex").await.is_empty());
}

#[tokio::test]
async fn only_the_owner_sets_storage_limits() {
    let server = start().await;
    let admin = server.add(&server.owner, "jo", "admin").await;
    server.add(&server.owner, "sam", "user").await;
    server.give_file("sam", "notes.txt").await;
    let sam_id = server.id_of("sam").await;
    let path = format!("/api/people/{sam_id}/storage-limit");
    let sam_storage = || async {
        let (_, list) = server
            .send("GET", "/api/people", Some(&server.owner), None)
            .await;
        list["people"]
            .as_array()
            .unwrap()
            .iter()
            .find(|person| person["username"] == "sam")
            .unwrap()["storage"]
            .clone()
    };
    assert_eq!(sam_storage().await, json!({ "used": 8, "limit": null }));

    let (status, body) = server
        .send("PUT", &path, Some(&admin), Some(json!({ "bytes": 1000 })))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error(&body), "Only the owner can set storage limits.");
    let (status, _) = server
        .send(
            "PUT",
            &path,
            Some(&server.owner),
            Some(json!({ "bytes": 0 })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = server
        .send(
            "PUT",
            &path,
            Some(&server.owner),
            Some(json!({ "bytes": 1000 })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(sam_storage().await, json!({ "used": 8, "limit": 1000 }));
    let usage = server
        .storage
        .usage(server.user_id("sam").await)
        .await
        .unwrap();
    assert_eq!(usage.quota, Some(1000));

    let (status, _) = server
        .send(
            "PUT",
            &path,
            Some(&server.owner),
            Some(json!({ "bytes": null })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(sam_storage().await, json!({ "used": 8, "limit": null }));

    // Nobody limits the owner, not even the owner here.
    let owner_id = server.id_of("alex").await;
    let (status, _) = server
        .send(
            "PUT",
            &format!("/api/people/{owner_id}/storage-limit"),
            Some(&server.owner),
            Some(json!({ "bytes": 1000 })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn new_people_start_with_the_default_storage_limit() {
    let server = start().await;
    let admin = server.add(&server.owner, "jo", "admin").await;
    let path = "/api/people/default-storage-limit";
    let limits = || async {
        let (_, list) = server
            .send("GET", "/api/people", Some(&server.owner), None)
            .await;
        let people: Vec<_> = list["people"]
            .as_array()
            .unwrap()
            .iter()
            .map(|person| {
                (
                    person["username"].as_str().unwrap().to_owned(),
                    person["storage"]["limit"].clone(),
                )
            })
            .collect();
        (list["default_storage_limit"].clone(), people)
    };
    assert_eq!(limits().await.0, Value::Null);

    // Only the owner sets it, and never to zero.
    let (status, body) = server
        .send("PUT", path, Some(&admin), Some(json!({ "bytes": 1000 })))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error(&body), "Only the owner can set storage limits.");
    let (status, _) = server
        .send(
            "PUT",
            path,
            Some(&server.owner),
            Some(json!({ "bytes": 0 })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = server
        .send(
            "PUT",
            path,
            Some(&server.owner),
            Some(json!({ "bytes": 1000 })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Someone an admin adds starts with it, and people who were already
    // here keep no limit.
    server.add(&admin, "sam", "user").await;
    let (default, people) = limits().await;
    assert_eq!(default, json!(1000));
    for (username, limit) in people {
        let expected = if username == "sam" {
            json!(1000)
        } else {
            Value::Null
        };
        assert_eq!(limit, expected, "{username}");
    }

    let (status, _) = server
        .send(
            "PUT",
            path,
            Some(&server.owner),
            Some(json!({ "bytes": null })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    server.add(&server.owner, "gil", "user").await;
    let (default, people) = limits().await;
    assert_eq!(default, Value::Null);
    let gil = people
        .iter()
        .find(|(username, _)| username == "gil")
        .unwrap();
    assert_eq!(gil.1, Value::Null);
}

#[tokio::test]
async fn only_the_owner_deletes_admins_and_nobody_deletes_the_owner() {
    let server = start().await;
    let admin = server.add(&server.owner, "jo", "admin").await;
    let jo_id = server.id_of("jo").await;
    let owner_id = server.id_of("alex").await;
    let delete = |username: &str| Some(json!({ "username": username, "files": "delete" }));

    for (id, username, by) in [
        (&jo_id, "jo", &admin),
        (&owner_id, "alex", &admin),
        (&owner_id, "alex", &server.owner),
    ] {
        let (status, _) = server
            .send(
                "DELETE",
                &format!("/api/people/{id}"),
                Some(by),
                delete(username),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{username}");
    }
    assert!(server.signed_in(&admin).await);
    let (status, _) = server
        .send(
            "DELETE",
            &format!("/api/people/{jo_id}"),
            Some(&server.owner),
            delete("jo"),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!server.signed_in(&admin).await);
}

#[tokio::test]
async fn people_change_their_own_name() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let rename = |body| server.send("PUT", "/api/account/name", Some(&sam), Some(body));

    // A new name needs no password.
    let (status, _) = rename(json!({ "username": "sam", "display_name": "Sam Lee" })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        server
            .identity
            .user_by_username("sam")
            .await
            .unwrap()
            .unwrap()
            .display_name,
        "Sam Lee"
    );

    // A new username, which everyone signs in with, does.
    let (status, body) = rename(json!({ "username": "samuel", "display_name": "Sam Lee" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error(&body).contains("current password isn't right"));
    let (status, _) = rename(json!({
        "username": "samuel",
        "display_name": "Sam Lee",
        "current_password": "battery staple",
    }))
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(server.signed_in(&sam).await, "the browser stays signed in");
    assert_eq!(
        server.sign_in("samuel", "battery staple").await,
        StatusCode::OK
    );

    // The owner renames themselves here, since the People page can't.
    let (status, _) = server
        .send(
            "PUT",
            "/api/account/name",
            Some(&server.owner),
            Some(json!({ "username": "alex", "display_name": "Alex" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn everyone_signed_in_can_find_people_to_share_with() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    // Waiting for a password, then turned off: neither is listed.
    let (status, _) = server
        .send(
            "POST",
            "/api/people",
            Some(&server.owner),
            Some(json!({ "username": "waiting", "display_name": "Waiting", "role": "user" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    server.add(&server.owner, "kim", "user").await;
    let kim = server.id_of("kim").await;
    let (status, _) = server
        .send(
            "POST",
            &format!("/api/people/{kim}/turn-off"),
            Some(&server.owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Away from home too, unlike People.
    let (status, people) = send(&server.away, "GET", "/api/directory", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{people}");
    let listed: Vec<_> = people
        .as_array()
        .unwrap()
        .iter()
        .map(|person| {
            (
                person["display_name"].as_str().unwrap(),
                person["username"].as_str().unwrap(),
                person["you"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(listed, [("Alex Kim", "alex", false), ("sam", "sam", true)]);
    assert!(people[0].get("role").is_none());

    let (status, _) = send(&server.away, "GET", "/api/directory", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn admins_choose_how_long_trash_and_versions_are_kept() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let path = "/api/admin/storage/retention";

    let (status, kept) = server.send("GET", path, Some(&server.owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kept, json!({ "trash_days": 30, "version_days": 30 }));

    let chosen = json!({ "trash_days": 90, "version_days": 7 });
    let (status, _) = server
        .send("PUT", path, Some(&sam), Some(chosen.clone()))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = server
        .send(
            "PUT",
            path,
            Some(&server.owner),
            Some(json!({ "trash_days": 3, "version_days": 7 })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error(&body).contains("7, 30, 90, or 365 days"));

    let (status, _) = server
        .send("PUT", path, Some(&server.owner), Some(chosen.clone()))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, kept) = server.send("GET", path, Some(&server.owner), None).await;
    assert_eq!(kept, chosen);
    assert_eq!(
        server.storage.retention().await.unwrap(),
        accordion_core::storage::Retention {
            trash_days: 90,
            version_days: 7
        }
    );
}

#[tokio::test]
async fn admins_choose_when_videos_are_converted() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let path = "/api/admin/previews";
    let automatic = accordion_core::thumbnails::VideoConversion::automatic().as_str();

    let (status, previews) = server.send("GET", path, Some(&server.owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(previews["convert_videos"], Value::Null);
    assert_eq!(previews["automatic"], automatic);
    assert!(previews["cores"].as_u64().unwrap() >= 1);
    assert_eq!(previews["space_percent"], 10);
    assert!(previews["limit"].as_u64().unwrap() > 0);

    let chosen = json!({ "convert_videos": "never", "space_percent": 20 });
    let (status, _) = server
        .send("PUT", path, Some(&sam), Some(chosen.clone()))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for wrong in [
        json!({ "convert_videos": "always", "space_percent": 20 }),
        json!({ "convert_videos": null, "space_percent": 15 }),
    ] {
        let (status, _) = server
            .send("PUT", path, Some(&server.owner), Some(wrong))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    let (status, previews) = server
        .send("PUT", path, Some(&server.owner), Some(chosen))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(previews["convert_videos"], "never");
    assert_eq!(previews["space_percent"], 20);
    // Back to what the hardware suits.
    let (_, previews) = server
        .send(
            "PUT",
            path,
            Some(&server.owner),
            Some(json!({ "convert_videos": null, "space_percent": 20 })),
        )
        .await;
    assert_eq!(previews["convert_videos"], Value::Null);
}

#[tokio::test]
async fn admins_at_home_choose_how_scans_and_pictures_are_read() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let path = "/api/admin/ocr";

    // On in English until someone chooses.
    let (status, ocr) = server.send("GET", path, Some(&server.owner), None).await;
    assert_eq!(status, StatusCode::OK, "{ocr}");
    assert_eq!(ocr["on"], true);
    assert_eq!(ocr["languages"], json!(["eng"]));
    assert_eq!(ocr["available"].as_array().unwrap().len(), 123);
    assert_eq!(ocr["max_languages"], 5);
    // Without its programs, this server can't read pictures, and says why.
    assert!(ocr["unavailable"].as_str().is_some(), "{ocr}");

    let chosen = json!({ "on": false, "languages": ["eng", "fra"] });
    let (status, _) = server
        .send("PUT", path, Some(&sam), Some(chosen.clone()))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &server.away,
        "PUT",
        path,
        Some(&server.owner),
        Some(chosen.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for wrong in [
        json!({ "on": true, "languages": [] }),
        json!({ "on": true, "languages": ["klingon"] }),
        json!({ "on": true, "languages": ["eng", "fra", "deu", "spa", "ita", "por"] }),
    ] {
        let (status, refused) = server
            .send("PUT", path, Some(&server.owner), Some(wrong))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    }

    let (status, ocr) = server
        .send("PUT", path, Some(&server.owner), Some(chosen.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{ocr}");
    assert_eq!(ocr["on"], false);
    assert_eq!(ocr["state"], "off");
    assert_eq!(ocr["languages"], json!(["eng", "fra"]));
    // The same again isn't logged twice.
    server
        .send("PUT", path, Some(&server.owner), Some(chosen))
        .await;
    let (_, log) = server
        .send("GET", "/api/admin/log", Some(&server.owner), None)
        .await;
    let changes: Vec<&Value> = log["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["action"] == "ocr_changed")
        .collect();
    assert_eq!(changes.len(), 1, "{log}");
    assert_eq!(changes[0]["details"]["languages"], json!(["eng", "fra"]));
    assert_eq!(changes[0]["details"]["on"], false);
}

#[tokio::test]
async fn admins_at_home_manage_groups_and_everyone_can_list_them() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let sam_id = server.id_of("sam").await;
    let alex_id = server.id_of("alex").await;

    // Everyone is there from the start, with every account in it.
    let (status, groups) = server.send("GET", "/api/groups", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{groups}");
    assert_eq!(groups.as_array().unwrap().len(), 1);
    assert_eq!(groups[0]["name"], "Everyone");
    assert_eq!(groups[0]["everyone"], true);
    assert_eq!(groups[0]["members"], json!([alex_id, sam_id]));

    // Only admins make groups, and only at home.
    let kids = json!({ "name": "Kids", "members": [sam_id] });
    let (status, _) = server
        .send("POST", "/api/groups", Some(&sam), Some(kids.clone()))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &server.away,
        "POST",
        "/api/groups",
        Some(&server.owner),
        Some(kids.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, group) = server
        .send("POST", "/api/groups", Some(&server.owner), Some(kids))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    assert_eq!(group["members"], json!([sam_id]));
    let id = group["id"].as_str().unwrap().to_owned();

    let (status, body) = server
        .send(
            "POST",
            "/api/groups",
            Some(&server.owner),
            Some(json!({ "name": "KIDS" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error(&body).contains("already a group"));

    let (status, group) = server
        .send(
            "PUT",
            &format!("/api/groups/{id}/name"),
            Some(&server.owner),
            Some(json!({ "name": "Children" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(group["name"], "Children");
    let (status, group) = server
        .send(
            "PUT",
            &format!("/api/groups/{id}/members"),
            Some(&server.owner),
            Some(json!({ "members": [alex_id, sam_id] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(group["members"], json!([alex_id, sam_id]));

    // Away from home, anyone signed in can still read them.
    let (status, groups) = send(&server.away, "GET", "/api/groups", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(groups[1]["name"], "Children");
    let (status, _) = send(&server.away, "GET", "/api/groups", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Everyone can't be changed.
    let everyone = groups[0]["id"].as_str().unwrap();
    let (status, body) = server
        .send(
            "DELETE",
            &format!("/api/groups/{everyone}"),
            Some(&server.owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error(&body).contains("Everyone"));

    let (status, _) = server
        .send("DELETE", &format!("/api/groups/{id}"), Some(&sam), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = server
        .send(
            "DELETE",
            &format!("/api/groups/{id}"),
            Some(&server.owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server
        .send(
            "DELETE",
            &format!("/api/groups/{id}"),
            Some(&server.owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn admins_at_home_change_someones_picture() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let sam_id = server.id_of("sam").await;
    let owner_id = server.id_of("alex").await;
    let picture = |id: &str| format!("/api/people/{id}/picture");

    let (status, body) = server
        .send(
            "PUT",
            &picture(&sam_id),
            Some(&server.owner),
            Some(json!({ "preset": "panda" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "preset": "panda" }));
    let (_, all) = server.send("GET", "/api/pictures", Some(&sam), None).await;
    assert_eq!(all, json!({ sam_id.clone(): { "preset": "panda" } }));

    // Not a standard user for someone else, and not away from home.
    let (status, _) = server
        .send(
            "PUT",
            &picture(&owner_id),
            Some(&sam),
            Some(json!({ "preset": "fox" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &server.away,
        "DELETE",
        &picture(&sam_id),
        Some(&server.owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = server
        .send("DELETE", &picture(&sam_id), Some(&server.owner), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, all) = server.send("GET", "/api/pictures", Some(&sam), None).await;
    assert_eq!(all, json!({}));
}

#[tokio::test]
async fn admins_at_home_name_the_server_and_everyone_sees_it() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;

    // Anyone can read it, for the sign-in page. A server set up before
    // names has none.
    let (status, body) = server.send("GET", "/api/server", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "name": null }));

    let rename = |name: &str| Some(json!({ "name": name }));
    let (status, _) = server
        .send("PUT", "/api/server/name", Some(&sam), rename("Sam's"))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &server.away,
        "PUT",
        "/api/server/name",
        Some(&server.owner),
        rename("Away"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = server
        .send("PUT", "/api/server/name", Some(&server.owner), rename("  "))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error(&body), "Enter a name for the server.");

    let (status, body) = server
        .send(
            "PUT",
            "/api/server/name",
            Some(&server.owner),
            rename(" Riverside "),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "name": "Riverside" }));
    let (_, body) = server.send("GET", "/api/server", None, None).await;
    assert_eq!(body["name"], "Riverside");

    // Sam sees it, and the welcome once.
    let (_, session) = server.send("GET", "/api/session", Some(&sam), None).await;
    assert_eq!(session["server_name"], "Riverside");
    assert_eq!(session["welcome"], true);
    let (status, _) = server
        .send("PUT", "/api/account/welcomed", Some(&sam), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, session) = server.send("GET", "/api/session", Some(&sam), None).await;
    assert_eq!(session["welcome"], false);

    // The admin log says who renamed it, and from what.
    let (_, log) = server
        .send("GET", "/api/admin/log", Some(&server.owner), None)
        .await;
    let renamed = log["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["action"] == "server_renamed")
        .expect("the rename is in the admin log");
    assert_eq!(
        renamed["details"],
        json!({ "from": null, "to": "Riverside" })
    );
}

#[tokio::test]
async fn admins_at_home_choose_the_time_zone() {
    let server = start().await;
    let sam = server.add(&server.owner, "sam", "user").await;
    let path = "/api/server/time-zone";
    let choose = |name: &str| Some(json!({ "name": name }));

    // Until someone chooses, it's the computer's.
    let (status, body) = server.send("GET", path, Some(&server.owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["chosen"], false);
    assert!(body["name"].is_string());

    // It's a server setting: admins only, and only on the home network.
    for (method, body) in [("GET", None), ("PUT", choose("Asia/Tokyo"))] {
        let (status, _) = server.send(method, path, Some(&sam), body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} as Sam");
        let (status, _) = send(&server.away, method, path, Some(&server.owner), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} away from home");
    }
    let (status, body) = server
        .send("PUT", path, Some(&server.owner), choose("Perth"))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        error(&body),
        "Accordion doesn't know the time zone Perth. Choose one from the list."
    );

    let (status, body) = server
        .send("PUT", path, Some(&server.owner), choose("Australia/Perth"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "name": "Australia/Perth", "chosen": true }));
    // Choosing the same one again changes nothing, and isn't logged twice.
    let (status, _) = server
        .send("PUT", path, Some(&server.owner), choose("Australia/Perth"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = server
        .send("PUT", path, Some(&server.owner), choose("Europe/Lisbon"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["name"], "Europe/Lisbon");
    let (_, body) = server.send("GET", path, Some(&server.owner), None).await;
    assert_eq!(body, json!({ "name": "Europe/Lisbon", "chosen": true }));

    // The admin log says who changed it, and from what.
    let (_, log) = server
        .send("GET", "/api/admin/log", Some(&server.owner), None)
        .await;
    let changes: Vec<&Value> = log["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["action"] == "time_zone_changed")
        .map(|event| &event["details"])
        .collect();
    // Newest first.
    assert_eq!(
        changes,
        [
            &json!({ "from": "Australia/Perth", "to": "Europe/Lisbon" }),
            &json!({ "from": null, "to": "Australia/Perth" }),
        ]
    );
}
