//! Accordion's sync client reaching two servers at once through tunnels of
//! its own (decision 23), the way Sam's laptop reaches the family's server
//! and an employer's from anywhere.
//!
//! Both servers really run their tunnels, and serve HTTPS through them.
//! They have the same home address and the same tunnel addresses, so the
//! only thing that tells them apart is which tunnel a request goes in. Their
//! names don't resolve, so nothing reaches them directly: the client has to
//! use the tunnels.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use accordion_core::db::Database;
use accordion_core::identity::{AuthMethod, Client as SessionClient, Identity, NewUser};
use accordion_gateway::Peer;
use accordion_gateway::address::AddressSource;
use accordion_gateway::tls::{self, CertStore};
use accordion_gateway::tunnel::Key;
use accordion_server::health::Health;
use accordion_server::network::AdminAccess;
use accordion_server::remote::{RemoteAccess, Site as RemoteSite};
use accordion_server::{AppState, Site, router};
use accordion_sync::add::{CodeSetup, add};
use accordion_sync::{Client, Error, Reach, Via};
use accordion_types::Role;
use axum::Router;
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use rustls::pki_types::CertificateDer;
use serde_json::Value;
use tower::ServiceExt;

/// Both servers' address on their home networks.
const HOME: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// Both servers' tunnel addresses.
const NETWORK: &str = "10.77.3.1";

struct Server {
    _data: tempfile::TempDir,
    name: &'static str,
    /// The routes, as a browser at home reaches them.
    app: Router,
    /// A browser's session, for making codes.
    browser: String,
    /// An app's session, as for an app added at home.
    app_session: String,
    cert: CertificateDer<'static>,
    /// Stops serving directly, as if the device left home.
    stop_direct: Option<tokio::sync::oneshot::Sender<()>>,
    /// The routes and port the direct way serves, to serve it again as if
    /// the device came home.
    direct: Option<(Router, u16)>,
}

/// How a test server serves.
enum Serve {
    /// HTTPS for its name, only through the tunnel.
    TunnelOnly,
    /// Plain HTTP on 127.0.0.1 at this port, and through the tunnel, as a
    /// development server does.
    Both(std::net::TcpListener),
}

/// A UDP port that was free a moment ago.
fn free_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A server called `name`, with remote access on and one person, who has
/// signed in from a browser and an app.
async fn start(name: &'static str, username: &str, serve: Serve) -> Server {
    let data = tempfile::tempdir().unwrap();
    let db = Database::open(&data.path().join("accordion.db")).unwrap();
    let identity = Identity::new(db.clone()).await.unwrap();
    // Remote access on, with the same tunnel addresses as the other server.
    RemoteAccess::open(db.clone(), identity.clone())
        .await
        .unwrap();
    let port = free_port();
    let key = Key::generate().to_base64();
    db.write(move |tx| {
        tx.execute(
            "INSERT INTO remote_access (id, turned_on, port, network, private_key, label)
             VALUES (1, 1, ?1, ?2, ?3, 'testlabel0')",
            (port, NETWORK, key),
        )
    })
    .await
    .unwrap();
    let remote = RemoteAccess::open(db, identity.clone()).await.unwrap();
    let web_port = match &serve {
        Serve::TunnelOnly => 443,
        Serve::Both(listener) => listener.local_addr().unwrap().port(),
    };
    let (mut connections, work) = remote.start(
        RemoteSite::Unnamed,
        Some(AddressSource::Fixed(HOME)),
        &[web_port],
        std::future::pending::<()>,
    );
    tokio::spawn(work);

    let user = identity
        .create_user(NewUser {
            username: username.into(),
            display_name: username.into(),
            role: Role::Owner,
            password: "correct horse".into(),
        })
        .await
        .unwrap();
    let (token, _) = identity
        .create_session(
            user.id,
            SessionClient::Browser,
            "Firefox",
            AuthMethod::Password,
        )
        .await
        .unwrap();
    let (app_session, _) = identity
        .create_session(
            user.id,
            SessionClient::App,
            "Alex's tablet",
            AuthMethod::Password,
        )
        .await
        .unwrap();
    let app = router(
        AppState {
            identity,
            setup: None,
            health: Health {
                remote: Some(remote.clone()),
                ..Health::default()
            },
            admin_access: AdminAccess::HomeNetwork,
            modules: Default::default(),
            backup: None,
            storage: None,
            updates: None,
            switches: None,
            events: None,
            live: None,
            remote: Some(remote.clone()),
            link_sharing: None,
            thumbnails: None,
            web: None,
            takeout: None,
            server_name: None,
            time_zones: None,
            texts: None,
        },
        &Site::Unnamed,
    );

    let certified = rcgen::generate_simple_self_signed(vec![name.to_owned()]).unwrap();
    let certs = CertStore::new();
    certs
        .set_pem(
            certified.cert.pem().as_bytes(),
            certified.signing_key.serialize_pem().as_bytes(),
        )
        .unwrap();
    let mut stop_direct = None;
    let mut direct = None;
    let tls_config = match serve {
        Serve::TunnelOnly => Some(tls::server_config(certs)),
        Serve::Both(listener) => {
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            stop_direct = Some(serve_direct(listener, app.clone()));
            direct = Some((app.clone(), port));
            None
        }
    };
    tokio::spawn(tls::serve_tunnel(
        connections.pop().unwrap(),
        tls_config,
        app.clone(),
        std::future::pending::<()>(),
    ));
    for _ in 0..100 {
        if remote
            .health()
            .is_some_and(|health| health.tunnel.listening.is_some())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    Server {
        _data: data,
        name,
        app: app.layer(MockConnectInfo(Peer {
            local: "192.168.1.20:443".parse().unwrap(),
            remote: "192.168.1.30:50000".parse().unwrap(),
        })),
        browser: token.as_str().to_owned(),
        app_session: app_session.as_str().to_owned(),
        cert: certified.cert.der().clone(),
        stop_direct,
        direct,
    }
}

/// Serves `app` as plain HTTP on `listener` until the returned sender
/// sends.
fn serve_direct(
    listener: tokio::net::TcpListener,
    app: Router,
) -> tokio::sync::oneshot::Sender<()> {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app.into_make_service_with_connect_info::<Peer>())
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });
    stop
}

impl Server {
    async fn send(&self, method: &str, path: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, self.name)
            .header(header::AUTHORIZATION, format!("Bearer {}", self.browser))
            .body(Body::empty())
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Makes a code in **Apps and devices**, and returns its whole setup.
    async fn code(&self) -> String {
        let (status, made) = self.send("POST", "/api/app-codes").await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["setup"].as_str().unwrap().to_owned()
    }

    fn reach(&self) -> Reach {
        Reach {
            trust: vec![self.cert.clone()],
            ..Reach::default()
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_app_reaches_two_servers_with_the_same_addresses_through_their_tunnels() {
    let home = start("home.test", "alex", Serve::TunnelOnly).await;
    let work = start("work.test", "sam", Serve::TunnelOnly).await;

    // A code's temporary key only redeems the code, even with a session.
    let setup = home.code().await;
    let parsed = CodeSetup::parse(&setup).unwrap();
    assert_eq!(parsed.server, "https://home.test");
    let temporary = Client::with_reach(
        &parsed.server,
        Some(home.browser.clone()),
        Reach {
            tunnel: Some(parsed.tunnel),
            ..home.reach()
        },
    )
    .unwrap();
    match temporary.me().await {
        Err(Error::Refused(message)) => {
            assert!(message.contains("only add an Accordion app"), "{message}");
        }
        other => panic!("the temporary key reached the server: {:?}", other.err()),
    }
    assert_eq!(temporary.via(), Some(Via::Tunnel));
    // One tunnel for each key, as on a real device: WireGuard sends replies
    // to wherever the key last spoke from.
    drop(temporary);

    // Adding both accounts with their codes' setups, through the codes'
    // temporary tunnels.
    let added_home = add(&setup, None, "Sam's laptop", home.reach())
        .await
        .unwrap();
    let added_work = add(&work.code().await, None, "Sam's laptop", work.reach())
        .await
        .unwrap();
    assert_eq!(added_home.server, "https://home.test");
    assert_eq!(added_work.server, "https://work.test");
    let home_tunnel = added_home.tunnel.unwrap();
    let work_tunnel = added_work.tunnel.unwrap();
    // The same addresses on both tunnels: only the tunnel tells them apart.
    assert_eq!(home_tunnel.address, work_tunnel.address);
    assert_eq!(home_tunnel.gateway, work_tunnel.gateway);
    assert_ne!(home_tunnel.server_key, work_tunnel.server_key);

    // Both at once, each through its own tunnel, each its own account.
    let client = |server: &Server, token: &str, tunnel| {
        Client::with_reach(
            &format!("https://{}", server.name),
            Some(token.to_owned()),
            Reach {
                tunnel: Some(tunnel),
                ..server.reach()
            },
        )
        .unwrap()
    };
    let home_client = client(&home, &added_home.signed_in.token, home_tunnel.clone());
    let work_client = client(&work, &added_work.signed_in.token, work_tunnel.clone());
    for _ in 0..3 {
        let (at_home, at_work) = tokio::join!(home_client.me(), work_client.me());
        assert_eq!(at_home.unwrap().username, "alex");
        assert_eq!(at_work.unwrap().username, "sam");
    }
    assert_eq!(home_client.via(), Some(Via::Tunnel));
    assert_eq!(work_client.via(), Some(Via::Tunnel));

    // Registering the key again, as the app does when it starts, keeps
    // the setup.
    let public = accordion_sync::tunnel::public_key(&home_tunnel.private_key).unwrap();
    let again = home_client.register_tunnel(&public).await.unwrap();
    assert_eq!(again.address, home_tunnel.address);

    // Signing the laptop out at home cuts off its tunnel there, and only
    // there.
    let (_, sessions) = home.send("GET", "/api/sessions").await;
    let laptop = sessions
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["device_name"] == "Sam's laptop")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, _) = home
        .send("DELETE", &format!("/api/sessions/{laptop}"))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // A new client, as after a restart, so no connection is left open.
    let signed_out = client(&home, &added_home.signed_in.token, home_tunnel);
    assert!(matches!(signed_out.me().await, Err(Error::Unreachable(_))));
    assert_eq!(work_client.me().await.unwrap().username, "sam");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_app_goes_direct_at_home_and_through_the_tunnel_away() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let mut home = start("home.test", "alex", Serve::Both(listener)).await;

    // An app added at home registers its key when it starts.
    let (private_key, public_key) = accordion_sync::tunnel::new_key();
    let at_home = Client::new(&origin, Some(home.app_session.clone())).unwrap();
    let tunnel = at_home
        .register_tunnel(&public_key)
        .await
        .unwrap()
        .with_key(private_key);

    // At home, the direct way answers first.
    let client = Client::with_reach(
        &origin,
        Some(home.app_session.clone()),
        Reach {
            tunnel: Some(tunnel.clone()),
            ..Reach::default()
        },
    )
    .unwrap();
    let client_tunnel = tunnel;
    assert_eq!(client.me().await.unwrap().username, "alex");
    assert_eq!(client.via(), Some(Via::Direct));

    // Away from home, the direct way stops answering, and the next
    // connection goes through the tunnel, with nothing to turn on.
    home.stop_direct.take().unwrap().send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut reached = None;
    for _ in 0..5 {
        if let Ok(me) = client.me().await {
            reached = Some(me.username);
            break;
        }
    }
    assert_eq!(reached.as_deref(), Some("alex"));
    assert_eq!(client.via(), Some(Via::Tunnel));

    // Back home, the direct way answers again. A connection the app
    // already has carries on through the tunnel, but once the app sees the
    // computer joined another network, the next connection goes direct.
    let (app, port) = home.direct.clone().unwrap();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    home.stop_direct = Some(serve_direct(listener, app));
    assert_eq!(client.me().await.unwrap().username, "alex");
    assert_eq!(client.via(), Some(Via::Tunnel));
    client.network_changed().await;
    let mut reached = None;
    for _ in 0..5 {
        if let Ok(me) = client.me().await {
            reached = Some(me.username);
            break;
        }
    }
    assert_eq!(reached.as_deref(), Some("alex"));
    assert_eq!(client.via(), Some(Via::Direct));

    // The app starting again makes a new tunnel with the same key, from a
    // new port, which the server follows.
    drop(client);
    let again = Client::with_reach(
        &origin,
        Some(home.app_session.clone()),
        Reach {
            tunnel: Some(client_tunnel),
            only: Some(Via::Tunnel),
            ..Reach::default()
        },
    )
    .unwrap();
    assert_eq!(again.me().await.unwrap().username, "alex");
}

/// An app that started before remote access was turned on, so it has no
/// tunnel. Renewing while it's home gets it one, without a restart, and
/// it carries on through the tunnel once it leaves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_app_without_a_tunnel_gets_one_without_restarting() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let mut home = start("home.test", "alex", Serve::Both(listener)).await;

    let client = Client::new(&origin, Some(home.app_session.clone())).unwrap();
    assert_eq!(client.me().await.unwrap().username, "alex");
    assert!(!client.has_tunnel());

    let setup = client.renew_tunnel().await.unwrap().unwrap();
    assert!(client.has_tunnel());
    // Renewing again with the same key changes nothing.
    assert_eq!(client.renew_tunnel().await.unwrap(), None);

    // Every clone shares the new tunnel, as the app's engine, File
    // Explorer, and browser proxy do.
    let clone = client.clone();
    home.stop_direct.take().unwrap().send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut reached = None;
    for _ in 0..5 {
        if let Ok(me) = clone.me().await {
            reached = Some(me.username);
            break;
        }
    }
    assert_eq!(reached.as_deref(), Some("alex"));
    assert_eq!(clone.via(), Some(Via::Tunnel));
    assert_eq!(client.via(), Some(Via::Tunnel));

    // The setup kept with the account works for the next start.
    let again = Client::with_reach(
        &origin,
        Some(home.app_session.clone()),
        Reach {
            tunnel: Some(setup),
            only: Some(Via::Tunnel),
            ..Reach::default()
        },
    )
    .unwrap();
    assert_eq!(again.me().await.unwrap().username, "alex");
}

/// A browser on a computer away from home, reaching the server through the
/// app's proxy and the account's tunnel (decision 25). The server's name
/// doesn't resolve, as at someone else's home, so only the tunnel reaches
/// it. The browser's TLS session runs to the server, checked against its
/// certificate, so the proxy carries only encrypted bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_browser_away_from_home_reaches_the_server_through_the_apps_proxy() {
    use accordion_sync::proxy::Proxy;
    use rustls::pki_types::ServerName;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let home = start("home.test", "alex", Serve::TunnelOnly).await;
    let added = add(&home.code().await, None, "Sam's laptop", home.reach())
        .await
        .unwrap();
    // The account's client, as the app syncs with, and the proxy sharing
    // its route and tunnel.
    let client = Client::with_reach(
        &added.server,
        Some(added.signed_in.token.clone()),
        Reach {
            tunnel: added.tunnel,
            ..home.reach()
        },
    )
    .unwrap();
    assert_eq!(client.me().await.unwrap().username, "alex");
    let proxy = Proxy::start().unwrap();
    proxy.serve("home", client.clone());
    assert!(proxy.script().contains("\"home.test\""));

    let mut browser = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    browser
        .write_all(b"CONNECT home.test:443 HTTP/1.1\r\nHost: home.test:443\r\n\r\n")
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(browser.read_u8().await.unwrap());
    }
    assert!(
        head.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&head)
    );

    let mut roots = rustls::RootCertStore::empty();
    roots.add(home.cert.clone()).unwrap();
    let tls = rustls::ClientConfig::builder_with_provider(ring_provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut browser = tokio_rustls::TlsConnector::from(std::sync::Arc::new(tls))
        .connect(ServerName::try_from("home.test").unwrap(), browser)
        .await
        .unwrap();
    // The person's own browser session, as after signing in there.
    let request = format!(
        "GET /api/session HTTP/1.1\r\nHost: home.test\r\nAuthorization: Bearer {}\r\n\
         Connection: close\r\n\r\n",
        home.browser
    );
    browser.write_all(request.as_bytes()).await.unwrap();
    let mut reply = Vec::new();
    let _ = browser.read_to_end(&mut reply).await;
    let reply = String::from_utf8_lossy(&reply);
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.contains("\"alex\""), "{reply}");
    assert_eq!(client.via(), Some(Via::Tunnel));
    assert_eq!(proxy.carried(), 1);
}

impl Server {
    /// Sends JSON as the admin's browser at home.
    async fn send_json(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, self.name)
            .header(header::AUTHORIZATION, format!("Bearer {}", self.browser))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Adds a person who hasn't set a password yet, and returns their ID.
    async fn add_person(&self, username: &str) -> String {
        let (status, added) = self
            .send_json(
                "POST",
                "/api/people",
                serde_json::json!({ "username": username, "display_name": username, "role": "user" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{added}");
        let (_, people) = self.send("GET", "/api/people").await;
        people["people"]
            .as_array()
            .unwrap()
            .iter()
            .find(|person| person["username"] == username)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The setup waiting for a person, as the People page shows it.
    async fn waiting_setup(&self, id: &str) -> Value {
        let (_, people) = self.send("GET", "/api/people").await;
        people["people"]
            .as_array()
            .unwrap()
            .iter()
            .find(|person| person["id"] == id)
            .unwrap()["device_setup"]
            .clone()
    }
}

/// A browser's answer: its status, its `Set-Cookie` session token if any,
/// and its body.
struct Answer {
    status: u16,
    session: Option<String>,
    body: Value,
}

/// Sends one request from a browser through the app's proxy, over its own
/// TLS session to the server.
async fn browse(
    proxy: &accordion_sync::proxy::Proxy,
    server: &Server,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Answer {
    use rustls::pki_types::ServerName;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    stream
        .write_all(
            format!(
                "CONNECT {name}:443 HTTP/1.1\r\nHost: {name}:443\r\n\r\n",
                name = server.name
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    assert!(
        head.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    let mut roots = rustls::RootCertStore::empty();
    roots.add(server.cert.clone()).unwrap();
    let tls = rustls::ClientConfig::builder_with_provider(ring_provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(tls))
        .connect(ServerName::try_from(server.name).unwrap(), stream)
        .await
        .unwrap();
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        server.name,
        body.len()
    );
    if !body.is_empty() {
        request.push_str("Content-Type: application/json\r\n");
    }
    if let Some(cookie) = cookie {
        request.push_str(&format!("Cookie: __Host-accordion-session={cookie}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(&body);
    tls.write_all(request.as_bytes()).await.unwrap();
    let mut reply = Vec::new();
    let _ = tls.read_to_end(&mut reply).await;
    let reply = String::from_utf8_lossy(&reply).into_owned();
    let (head, rest) = reply.split_once("\r\n\r\n").unwrap();
    let status = head[9..12].parse().unwrap();
    let session = head.lines().find_map(|line| {
        let value = line.strip_prefix("set-cookie: __Host-accordion-session=")?;
        let token = value.split(';').next()?;
        (!token.is_empty()).then(|| token.to_owned())
    });
    // The body may come in chunks.
    let json = rest
        .find(['{', '['])
        .and_then(|start| {
            let end = rest.rfind(['}', ']'])?;
            serde_json::from_str(&rest[start..=end]).ok()
        })
        .unwrap_or(Value::Null);
    Answer {
        status,
        session,
        body: json,
    }
}

/// Undoes percent-encoding.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// A query's fields, decoded.
fn query_fields(query: &str) -> std::collections::HashMap<String, String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), decode(value)))
        .collect()
}

/// An admin sets up a computer for someone new, who lives elsewhere
/// (decision 25). The person pastes the setup into the app, which opens
/// their browser at the welcome page through its proxy and the setup's
/// temporary tunnel. They choose a password, approve the app, and from
/// then on the app and the browser use the app's own tunnel.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_setup_made_for_someone_new_signs_them_in_from_another_home() {
    use accordion_sync::add::BrowserSetup;
    use accordion_sync::oauth::{DESKTOP_CLIENT_ID, Pending};
    use accordion_sync::proxy::Proxy;

    let home = start("home.test", "alex", Serve::TunnelOnly).await;
    let sam = home.add_person("sam").await;
    let (status, made) = home
        .send("POST", &format!("/api/people/{sam}/device-setup"))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["away"], true);
    assert_eq!(made["welcome"], true);
    assert_eq!(home.waiting_setup(&sam).await["id"], made["id"]);

    // On Sam's computer, at another home.
    let setup = BrowserSetup::parse(made["text"].as_str().unwrap()).unwrap();
    assert!(setup.tunnel.is_some());
    let pending = Pending::for_setup(DESKTOP_CLIENT_ID, &setup, "Sam's laptop", home.reach())
        .await
        .unwrap();
    let proxy = Proxy::start().unwrap();
    proxy.serve("setup", pending.client().clone());
    let (path, welcome) = pending
        .url
        .strip_prefix("https://home.test")
        .unwrap()
        .split_once('#')
        .unwrap();
    let welcome = decode(welcome);
    let authorize = decode(path.strip_prefix("/welcome?next=").unwrap());
    let request = query_fields(authorize.strip_prefix("/oauth/authorize?").unwrap());
    let finishing = tokio::spawn(pending.finish());

    // The setup's key reaches only the pages that sign in.
    let refused = browse(&proxy, &home, "GET", "/api/people", None, None).await;
    assert_eq!(refused.status, 403, "{}", refused.body);
    assert!(
        refused.body["error"]
            .as_str()
            .unwrap()
            .contains("approve the app")
    );
    let page = browse(
        &proxy,
        &home,
        "POST",
        "/api/welcome/check",
        None,
        Some(serde_json::json!({ "token": welcome })),
    )
    .await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert_eq!(page.body["username"], "sam");

    // Sam chooses a password, which signs the browser in, then approves
    // the app.
    let chosen = browse(
        &proxy,
        &home,
        "POST",
        "/api/welcome",
        None,
        Some(serde_json::json!({ "token": welcome, "password": "sams own password" })),
    )
    .await;
    assert_eq!(chosen.status, 200, "{}", chosen.body);
    let cookie = chosen.session.expect("the browser is signed in");
    let approved = browse(
        &proxy,
        &home,
        "POST",
        "/api/oauth/approve",
        Some(&cookie),
        Some(serde_json::json!({
            "response_type": request["response_type"],
            "client_id": request["client_id"],
            "redirect_uri": request["redirect_uri"],
            "code_challenge": request["code_challenge"],
            "code_challenge_method": request["code_challenge_method"],
            "state": request["state"],
            "device_name": request["device_name"],
        })),
    )
    .await;
    assert_eq!(approved.status, 200, "{}", approved.body);
    // Still signed in only for signing in: the rest waits for the app.
    let drive = browse(
        &proxy,
        &home,
        "GET",
        "/api/account/device-setups",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(drive.status, 403);

    // The browser goes back to the app, on this computer.
    let redirect = approved.body["redirect"].as_str().unwrap().to_owned();
    let back = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rest = redirect.strip_prefix("http://").unwrap();
        let (authority, path) = rest.split_at(rest.find('/').unwrap());
        let mut stream = tokio::net::TcpStream::connect(authority).await.unwrap();
        stream
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply).await;
        String::from_utf8_lossy(&reply).into_owned()
    });
    let added = finishing.await.unwrap().unwrap();
    assert!(back.await.unwrap().contains("/oauth/done"));
    assert_eq!(added.signed_in.username, "sam");
    assert!(
        home.waiting_setup(&sam).await.is_null(),
        "the setup is used up"
    );

    // The app's own tunnel now carries its syncing and the browser.
    let client = Client::with_reach(
        &added.server,
        Some(added.signed_in.token.clone()),
        Reach {
            tunnel: added.tunnel,
            ..home.reach()
        },
    )
    .unwrap();
    assert_eq!(client.me().await.unwrap().username, "sam");
    proxy.forget("setup");
    proxy.serve("home", client.clone());
    let mine = browse(
        &proxy,
        &home,
        "GET",
        "/api/account/device-setups",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(mine.status, 200, "{}", mine.body);
    assert_eq!(mine.body, serde_json::json!([]));
    assert_eq!(client.via(), Some(Via::Tunnel));
}

/// Signing in as anyone but the person a setup is for, through its
/// temporary key, cancels the setup (decision 25), so an admin who made it
/// can't use it to set up a computer as themselves, and nobody else can
/// use a setup they intercepted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn signing_in_as_someone_else_through_a_setup_cancels_it() {
    use accordion_sync::add::BrowserSetup;
    use accordion_sync::oauth::{DESKTOP_CLIENT_ID, Pending};
    use accordion_sync::proxy::Proxy;

    let home = start("home.test", "alex", Serve::TunnelOnly).await;
    let sam = home.add_person("sam").await;
    let (status, made) = home
        .send("POST", &format!("/api/people/{sam}/device-setup"))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let setup = BrowserSetup::parse(made["text"].as_str().unwrap()).unwrap();
    let pending = Pending::for_setup(DESKTOP_CLIENT_ID, &setup, "Laptop", home.reach())
        .await
        .unwrap();
    let proxy = Proxy::start().unwrap();
    proxy.serve("setup", pending.client().clone());

    // Approving the app as whoever this browser was signed in as is
    // refused, without canceling the setup.
    let approve = browse(
        &proxy,
        &home,
        "POST",
        "/api/oauth/approve",
        Some(&home.browser),
        Some(serde_json::json!({})),
    )
    .await;
    assert_eq!(approve.status, 403, "{}", approve.body);
    assert!(
        approve.body["error"]
            .as_str()
            .unwrap()
            .contains("someone else")
    );
    assert!(!home.waiting_setup(&sam).await.is_null());

    let signed_in = browse(
        &proxy,
        &home,
        "POST",
        "/api/session",
        None,
        Some(serde_json::json!({ "username": "alex", "password": "correct horse" })),
    )
    .await;
    assert_eq!(signed_in.status, 403, "{}", signed_in.body);
    assert!(
        signed_in.body["error"]
            .as_str()
            .unwrap()
            .contains("canceled")
    );
    assert!(signed_in.session.is_none());
    assert!(
        home.waiting_setup(&sam).await.is_null(),
        "the setup is canceled"
    );
    // Its key no longer reaches the server.
    let mut cut_off = false;
    for _ in 0..50 {
        let pending_client = pending.client().clone();
        if tokio::time::timeout(Duration::from_secs(2), pending_client.open_stream())
            .await
            .map_or(true, |opened| opened.is_err())
        {
            cut_off = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(cut_off, "the setup's key still reaches the server");
}

// The provider the server uses, which rustls 0.23.48 deprecates.
#[allow(deprecated)]
fn ring_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    std::sync::Arc::new(rustls::crypto::ring::default_provider())
}
