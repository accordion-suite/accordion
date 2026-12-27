//! Thunderbird's autoconfig file, for mail apps (decision 44).
//!
//! Thunderbird looks for `https://autoconfig.{domain}/mail/config-v1.1.xml`,
//! then `https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml`. Mail
//! points `autoconfig` names here and the server answers for them with a
//! certificate of their own (see [`crate::internet`]). A request for one of
//! those names reaches only Mail's file, at `/api/mail/autoconfig`, as a
//! request for the server's own name, so nothing else is served under them.

use axum::extract::{Request, State};
use axum::http::header::HOST;
use axum::http::{HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::internet::Internet;

/// Where Mail answers.
const MAIL_FILE: &str = "/api/mail/autoconfig";

const PATHS: &[&str] = &[
    "/mail/config-v1.1.xml",
    "/.well-known/autoconfig/mail/config-v1.1.xml",
];

/// Middleware, outside the check of the server's own name.
pub async fn autoconfig(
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
}
