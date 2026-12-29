//! Thunderbird's autoconfig file, for mail apps (decision 44).
//!
//! Thunderbird looks for `https://autoconfig.{domain}/mail/config-v1.1.xml`,
//! then `https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml`. Mail
//! points `autoconfig` names here and the server answers for them with a
//! certificate of their own (see [`crate::internet`]). A request for one of
//! those names reaches only Mail's file, at `/api/mail/autoconfig`, as a
//! request for the server's own name, so nothing else is served under them.

use axum::Router;
use axum::extract::{Request, State};
use axum::http::header::HOST;
use axum::http::{HeaderValue, StatusCode, Uri};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};

use crate::internet::Internet;

/// Where Mail answers.
const MAIL_FILE: &str = "/api/mail/autoconfig";

const PATHS: &[&str] = &[
    "/mail/config-v1.1.xml",
    "/.well-known/autoconfig/mail/config-v1.1.xml",
];

/// `router` with Thunderbird's requests sent on to Mail's file.
///
/// The middleware goes around the router rather than on it: a router's own
/// layers run once it has chosen a route, so a request changed there would
/// still reach the route it came for, such as the web app's `/mail` page.
pub fn around(router: Router, internet: Option<Internet>) -> Router {
    Router::new()
        .fallback_service(router)
        .layer(from_fn_with_state(internet, autoconfig))
}

/// Middleware, outside the check of the server's own name.
async fn autoconfig(
    State(internet): State<Option<Internet>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(internet) = internet else {
        return next.run(request).await;
    };
    let other = host(&request).is_some_and(|host| internet.answers_for(&host));
    let wanted = PATHS.contains(&request.uri().path());
    match (other, wanted, internet.server_name()) {
        (_, true, Some(name)) => next.run(to_mail(request, &name)).await,
        (true, _, _) => StatusCode::NOT_FOUND.into_response(),
        _ => next.run(request).await,
    }
}

/// The name a request is for, without a port, lowercase.
fn host(request: &Request) -> Option<String> {
    let authority = request
        .uri()
        .authority()
        .map(|authority| authority.host().to_owned())
        .or_else(|| {
            let header = request.headers().get(HOST)?.to_str().ok()?;
            Some(
                header
                    .rsplit_once(':')
                    .map_or(header, |(host, _)| host)
                    .to_owned(),
            )
        })?;
    Some(authority.trim_end_matches('.').to_ascii_lowercase())
}

/// The same request, for Mail's file at the server's own name.
fn to_mail(mut request: Request, name: &str) -> Request {
    let path = match request.uri().query() {
        Some(query) => format!("{MAIL_FILE}?{query}"),
        None => MAIL_FILE.to_owned(),
    };
    if let Ok(uri) = path.parse::<Uri>() {
        *request.uri_mut() = uri;
    }
    if let Ok(host) = HeaderValue::from_str(name) {
        request.headers_mut().insert(HOST, host);
    }
    request
}

#[cfg(test)]
mod tests {
    use axum::body::Body;

    use super::*;

    #[test]
    fn finds_the_host_and_keeps_the_question() {
        let request = Request::builder()
            .uri("/mail/config-v1.1.xml?emailaddress=sam%40example.com")
            .header(HOST, "Autoconfig.Example.com:443")
            .body(Body::empty())
            .unwrap();
        assert_eq!(host(&request).as_deref(), Some("autoconfig.example.com"));
        let changed = to_mail(request, "home.example.com");
        assert_eq!(
            changed.uri().to_string(),
            "/api/mail/autoconfig?emailaddress=sam%40example.com"
        );
        assert_eq!(changed.headers()[HOST], "home.example.com");

        let http2 = Request::builder()
            .uri("https://autoconfig.example.com/mail/config-v1.1.xml")
            .body(Body::empty())
            .unwrap();
        assert_eq!(host(&http2).as_deref(), Some("autoconfig.example.com"));
        assert_eq!(
            to_mail(http2, "home.example.com").uri().to_string(),
            "/api/mail/autoconfig"
        );
    }

    /// Thunderbird's addresses reach Mail's file, not the route they'd
    /// match by their path, such as the web app's `/mail` pages.
    #[tokio::test]
    async fn thunderbirds_requests_reach_mails_file() {
        use axum::routing::get;
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let routes = Router::new()
            .route("/mail/{*rest}", get(|| async { "the web app" }))
            .route(
                MAIL_FILE,
                get(|request: Request| async move {
                    let host = request.headers()[HOST].to_str().unwrap().to_owned();
                    let query = request.uri().query().unwrap_or_default().to_owned();
                    format!("Mail's file for {host}: {query}")
                }),
            );
        let internet =
            Internet::answering_for_tests("home.example.com", &["autoconfig.example.com"]);
        let app = around(routes, Some(internet));
        let ask = |host: &'static str, path: &'static str| {
            let app = app.clone();
            async move {
                let request = Request::get(path)
                    .header(HOST, host)
                    .body(Body::empty())
                    .unwrap();
                let response = app.oneshot(request).await.unwrap();
                let status = response.status();
                let body = response.into_body().collect().await.unwrap().to_bytes();
                (status, String::from_utf8(body.to_vec()).unwrap())
            }
        };

        let file = "Mail's file for home.example.com: emailaddress=sam%40example.com".to_owned();
        assert_eq!(
            ask(
                "autoconfig.example.com",
                "/mail/config-v1.1.xml?emailaddress=sam%40example.com"
            )
            .await,
            (StatusCode::OK, file.clone())
        );
        assert_eq!(
            ask(
                "autoconfig.example.com",
                "/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress=sam%40example.com"
            )
            .await,
            (StatusCode::OK, file.clone())
        );
        assert_eq!(
            ask(
                "home.example.com",
                "/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress=sam%40example.com"
            )
            .await,
            (StatusCode::OK, file)
        );
        // Nothing else is served under the other names, and the server's
        // own pages stay as they are.
        assert_eq!(
            ask("autoconfig.example.com", "/mail/inbox").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ask("home.example.com", "/mail/inbox").await,
            (StatusCode::OK, "the web app".to_owned())
        );
    }
}
