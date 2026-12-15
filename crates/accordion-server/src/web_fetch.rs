//! Fetching from web addresses for someone else, such as the pictures in a
//! message (decision 44). The sender sees the server's address rather than
//! the reader's, and nothing in the request says who asked.
//!
//! Only public addresses are reached. A name is looked up here and the
//! connection goes to an address that was checked, so a name that changes
//! its answer between a check and the connection can't lead to the home
//! network. Each redirect is checked the same way.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use accordion_gateway::lookups::Lookups;
use accordion_module::BoxFuture;
use accordion_module::internet::{FetchError, Fetched, Published, is_public};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Bytes;
use hyper::header::{ACCEPT, CONTENT_TYPE, LOCATION, USER_AGENT};
use hyper::http::uri::Scheme;
use hyper::{Request, Uri};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::connect::dns::Name;
use hyper_util::rt::TokioExecutor;
use tokio::sync::watch;

/// A fetch that takes longer than this has stalled.
const TIMEOUT: Duration = Duration::from_secs(20);

const MAX_REDIRECTS: usize = 5;

/// What the resolver says about a name that leads nowhere public, so the
/// error can be told apart from one that may work later.
const NOT_PUBLIC: &str = "not a public address";

/// What's fetched, which decides what it may do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// As a browser would, following redirects.
    Picture,
    /// Over HTTPS, where it is.
    Exactly,
}

#[derive(Clone)]
pub(crate) struct WebFetcher {
    client: Client<HttpsConnector<HttpConnector<PublicOnly>>, Empty<Bytes>>,
}

impl WebFetcher {
    /// `own` is the address record the server keeps, whose address is never
    /// fetched from either: it leads back to this server or its router.
    pub(crate) fn new(lookups: Lookups, own: watch::Receiver<Published>) -> Result<Self, String> {
        // rustls 0.23.48 deprecates *ring*, which has no post-quantum key
        // exchange. Accordion keeps it until moving to aws-lc-rs is decided.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut http = HttpConnector::new_with_resolver(PublicOnly { lookups, own });
        http.enforce_http(false);
        http.set_connect_timeout(Some(Duration::from_secs(10)));
        let connector = HttpsConnectorBuilder::new()
            .with_provider_and_platform_verifier(provider)
            .map_err(|err| format!("Accordion couldn't load the system's certificates: {err}"))?
            .https_or_http()
            .enable_http1()
            .enable_http2()
            .wrap_connector(http);
        Ok(Self {
            client: Client::builder(TokioExecutor::new()).build(connector),
        })
    }

    pub(crate) async fn fetch(&self, address: &str, max: usize) -> Result<Fetched, FetchError> {
        self.fetch_as(address, max, How::Picture).await
    }

    /// Fetches a policy, such as a domain's MTA-STS one: only over HTTPS,
    /// and never from where a redirect leads (RFC 8461).
    pub(crate) async fn fetch_exactly(
        &self,
        address: &str,
        max: usize,
    ) -> Result<Fetched, FetchError> {
        self.fetch_as(address, max, How::Exactly).await
    }

    async fn fetch_as(&self, address: &str, max: usize, how: How) -> Result<Fetched, FetchError> {
        tokio::time::timeout(TIMEOUT, self.follow(address, max, how))
            .await
            .unwrap_or_else(|_| {
                Err(FetchError::Failed(format!(
                    "Nothing came within {} seconds.",
                    TIMEOUT.as_secs()
                )))
            })
    }

    async fn follow(&self, address: &str, max: usize, how: How) -> Result<Fetched, FetchError> {
        let mut uri = allowed(address.parse().map_err(|_| FetchError::NotPublic)?)?;
        if how == How::Exactly && uri.scheme() != Some(&Scheme::HTTPS) {
            return Err(FetchError::NotPublic);
        }
        let accept = match how {
            How::Picture => "image/avif,image/webp,image/png,image/*;q=0.8",
            How::Exactly => "text/plain",
        };
        for _ in 0..=MAX_REDIRECTS {
            let request = Request::get(uri.clone())
                .header(USER_AGENT, "Accordion")
                .header(ACCEPT, accept)
                .body(Empty::new())
                .map_err(|_| FetchError::NotPublic)?;
            let response = self.client.request(request).await.map_err(|err| {
                if leads_nowhere_public(&err) {
                    FetchError::NotPublic
                } else {
                    FetchError::Failed(format!("Accordion couldn't reach it ({})", innermost(&err)))
                }
            })?;
            let status = response.status();
            if status.is_redirection() && how == How::Picture {
                uri = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|location| location.to_str().ok())
                    .and_then(|location| next(&uri, location))
                    .ok_or(FetchError::NotPublic)
                    .and_then(allowed)?;
                continue;
            }
            if !status.is_success() {
                return Err(FetchError::Status(status.as_u16()));
            }
            let kind = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|kind| kind.to_str().ok())
                .map(str::to_owned);
            let body = Limited::new(response.into_body(), max)
                .collect()
                .await
                .map_err(|err| {
                    if err.is::<http_body_util::LengthLimitError>() {
                        FetchError::TooBig
                    } else {
                        FetchError::Failed(format!("It stopped partway ({err})."))
                    }
                })?
                .to_bytes();
            return Ok(Fetched {
                kind,
                body: body.to_vec(),
            });
        }
        Err(FetchError::Failed(
            "It redirected too many times.".to_owned(),
        ))
    }
}

/// `uri`, if it's `http` or `https` on the usual port, at a name or a
/// public address. A name's addresses are checked when it's looked up.
fn allowed(uri: Uri) -> Result<Uri, FetchError> {
    let usual = match uri.scheme_str() {
        Some(scheme) if scheme.eq_ignore_ascii_case("https") => 443,
        Some(scheme) if scheme.eq_ignore_ascii_case("http") => 80,
        _ => return Err(FetchError::NotPublic),
    };
    let host = uri.host().ok_or(FetchError::NotPublic)?;
    if uri.port_u16().is_some_and(|port| port != usual)
        || uri
            .authority()
            .is_some_and(|whole| whole.as_str().contains('@'))
    {
        return Err(FetchError::NotPublic);
    }
    let literal = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(address) = literal.parse::<IpAddr>()
        && !is_public(address)
    {
        return Err(FetchError::NotPublic);
    }
    // Names without a dot are this network's, such as `router`.
    if literal.parse::<IpAddr>().is_err() && !literal.trim_end_matches('.').contains('.') {
        return Err(FetchError::NotPublic);
    }
    Ok(uri)
}

/// Where a redirect from `from` to `location` leads.
fn next(from: &Uri, location: &str) -> Option<Uri> {
    if let Ok(uri) = location.parse::<Uri>()
        && uri.scheme().is_some()
    {
        return Some(uri);
    }
    let mut parts = from.clone().into_parts();
    parts.path_and_query = Some(if location.starts_with('/') {
        location.parse().ok()?
    } else {
        let path = from.path();
        let folder = &path[..path.rfind('/').map_or(0, |at| at + 1)];
        format!("{folder}{location}").parse().ok()?
    });
    Uri::from_parts(parts).ok()
}

fn leads_nowhere_public(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut source = Some(err);
    while let Some(err) = source {
        if err.to_string() == NOT_PUBLIC {
            return true;
        }
        source = err.source();
    }
    false
}

fn innermost(err: &(dyn std::error::Error + 'static)) -> String {
    let mut err = err;
    while let Some(source) = err.source() {
        err = source;
    }
    err.to_string()
}

/// Looks names up with the server's own lookups, and gives the connection
/// only public addresses.
#[derive(Clone)]
struct PublicOnly {
    lookups: Lookups,
    own: watch::Receiver<Published>,
}

impl tower::Service<Name> for PublicOnly {
    type Response = std::vec::IntoIter<SocketAddr>;
    type Error = io::Error;
    type Future = BoxFuture<io::Result<Self::Response>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, name: Name) -> Self::Future {
        let lookups = self.lookups.clone();
        let own = self.own.borrow().address;
        Box::pin(async move {
            let found = lookups
                .addresses(name.as_str())
                .await
                .map_err(|err| io::Error::other(err.to_string()))?;
            let public: Vec<SocketAddr> = found
                .into_iter()
                .filter(|address| is_public(*address) && Some(*address) != own)
                .map(|address| SocketAddr::new(address, 0))
                .collect();
            if public.is_empty() {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, NOT_PUBLIC));
            }
            Ok(public.into_iter())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(address: &str) -> Result<Uri, FetchError> {
        allowed(address.parse().map_err(|_| FetchError::NotPublic)?)
    }

    #[test]
    fn only_web_addresses_on_the_usual_ports() {
        for fine in [
            "https://cdn.example.com/a.png",
            "http://cdn.example.com:80/a.png",
            "https://cdn.example.com:443/a.png?w=600",
            "https://8.8.8.8/a.png",
            "https://[2606:4700::1111]/a.png",
            "HTTPS://cdn.example.com./a.png",
        ] {
            assert!(checked(fine).is_ok(), "{fine}");
        }
        for refused in [
            "ftp://cdn.example.com/a.png",
            "file:///etc/passwd",
            "https://cdn.example.com:8443/a.png",
            "http://cdn.example.com:25/",
            "http://192.168.1.1/admin",
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://169.254.169.254/latest/meta-data/",
            "http://router/",
            "http://localhost/",
            "https://user@cdn.example.com/a.png",
            "//cdn.example.com/a.png",
            "a.png",
        ] {
            assert!(checked(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn follows_redirects_as_a_browser_would() {
        let from: Uri = "https://a.example/x/y.png?s=1".parse().unwrap();
        let to = |location| next(&from, location).map(|uri| uri.to_string());
        assert_eq!(to("/z.png").as_deref(), Some("https://a.example/z.png"));
        assert_eq!(to("z.png").as_deref(), Some("https://a.example/x/z.png"));
        assert_eq!(
            to("http://b.example/q").as_deref(),
            Some("http://b.example/q")
        );
    }

    /// Reaches the real internet, so it's left out unless asked for:
    /// `cargo test -p accordion-server web_fetch -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn fetches_from_the_internet_and_never_from_here() {
        let fetcher =
            WebFetcher::new(Lookups::default(), watch::channel(Published::default()).1).unwrap();
        let found = fetcher
            .fetch("https://www.google.com/favicon.ico", 1024 * 1024)
            .await
            .unwrap();
        assert!(!found.body.is_empty());
        assert_eq!(
            fetcher
                .fetch("https://www.google.com/favicon.ico", 10)
                .await,
            Err(FetchError::TooBig)
        );
        // A public name for 127.0.0.1.
        assert_eq!(
            fetcher.fetch("http://localtest.me/", 1024).await,
            Err(FetchError::NotPublic)
        );
    }
}
