//! Downloads release files, following redirects, with a size limit.
//!
//! Requests carry no cookies and a user agent with no version, so they say
//! nothing about the server (decision 12).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use accordion_update::Sha256;

use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{LOCATION, USER_AGENT};
use hyper::{Request, Response, StatusCode, Uri};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use tokio::io::AsyncWriteExt;

/// A download of release information that takes longer than this has
/// stalled.
const TIMEOUT: Duration = Duration::from_secs(60);
/// Packages are bigger, and some connections are slow.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// GitHub sends a download through two redirects.
const MAX_REDIRECTS: usize = 5;

#[derive(Clone)]
pub(crate) struct Fetcher {
    client: Client<HttpsConnector<HttpConnector>, Empty<Bytes>>,
}

pub(crate) enum Fetched {
    Found {
        body: Bytes,
        /// Where the first redirect pointed, if there was one.
        first_redirect: Option<Uri>,
    },
    NotFound,
}

impl Fetcher {
    /// Trusts the operating system's certificate authorities, like the
    /// gateway's clients. `allow_http` is for tests against a local server.
    pub(crate) fn new(allow_http: bool) -> Result<Self, String> {
        // rustls 0.23.48 deprecates *ring*, which has no post-quantum key
        // exchange. Accordion keeps it until moving to aws-lc-rs is decided.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let builder = HttpsConnectorBuilder::new()
            .with_provider_and_platform_verifier(provider)
            .map_err(|err| format!("Accordion couldn't load the system's certificates: {err}"))?;
        let builder = if allow_http {
            builder.https_or_http()
        } else {
            builder.https_only()
        };
        let connector = builder.enable_http1().enable_http2().build();
        Ok(Self {
            client: Client::builder(TokioExecutor::new()).build(connector),
        })
    }

    /// Downloads `url`, up to `limit` bytes.
    pub(crate) async fn get(&self, url: &str, limit: usize) -> Result<Fetched, String> {
        let uri = parse(url)?;
        let host = host(&uri);
        let fetch = async {
            let Some((response, first_redirect)) = self.follow(uri).await? else {
                return Ok(Fetched::NotFound);
            };
            let body = Limited::new(response.into_body(), limit)
                .collect()
                .await
                .map_err(|err| {
                    if err.is::<http_body_util::LengthLimitError>() {
                        format!("{host} sent more update information than expected")
                    } else {
                        format!("the download from {host} stopped partway ({err})")
                    }
                })?
                .to_bytes();
            Ok(Fetched::Found {
                body,
                first_redirect,
            })
        };
        tokio::time::timeout(TIMEOUT, fetch).await.map_err(|_| {
            format!(
                "{host} didn't finish sending the update information within {} seconds",
                TIMEOUT.as_secs()
            )
        })?
    }

    /// Downloads `url` into the file at `to`, up to `limit` bytes, and
    /// returns its SHA-256.
    pub(crate) async fn download(
        &self,
        url: &str,
        to: &Path,
        limit: u64,
    ) -> Result<[u8; 32], String> {
        self.download_reporting(url, to, limit, &|_| {}).await
    }

    /// Like `download`, calling `progress` with how many bytes have come,
    /// every megabyte or so and at the end.
    pub(crate) async fn download_reporting(
        &self,
        url: &str,
        to: &Path,
        limit: u64,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<[u8; 32], String> {
        let uri = parse(url)?;
        let host = host(&uri);
        let name = uri.path().rsplit('/').next().unwrap_or_default().to_owned();
        let download = async {
            let (response, _) = self
                .follow(uri)
                .await?
                .ok_or_else(|| format!("{host} doesn't have {name}"))?;
            let mut file = tokio::fs::File::create(to)
                .await
                .map_err(|err| format!("Accordion couldn't save the download ({err})"))?;
            let mut body = response.into_body();
            let mut sum = Sha256::default();
            let mut length = 0;
            let mut reported = 0;
            while let Some(frame) = body.frame().await {
                let frame = frame
                    .map_err(|err| format!("the download from {host} stopped partway ({err})"))?;
                let Ok(data) = frame.into_data() else {
                    continue;
                };
                length += data.len() as u64;
                if length > limit {
                    return Err(format!("{host} sent a bigger {name} than expected"));
                }
                if length - reported >= 1024 * 1024 {
                    progress(length);
                    reported = length;
                }
                sum.update(&data);
                file.write_all(&data)
                    .await
                    .map_err(|err| format!("Accordion couldn't save the download ({err})"))?;
            }
            file.sync_all()
                .await
                .map_err(|err| format!("Accordion couldn't save the download ({err})"))?;
            progress(length);
            Ok(sum.finish())
        };
        tokio::time::timeout(DOWNLOAD_TIMEOUT, download)
            .await
            .map_err(|_| {
                format!(
                    "the download from {host} didn't finish within {} minutes",
                    DOWNLOAD_TIMEOUT.as_secs() / 60
                )
            })?
    }

    /// Follows redirects to the file. `None` means it isn't there, and the
    /// second part is where the first redirect pointed, if there was one.
    async fn follow(
        &self,
        mut uri: Uri,
    ) -> Result<Option<(Response<Incoming>, Option<Uri>)>, String> {
        let mut first_redirect = None;
        for _ in 0..=MAX_REDIRECTS {
            let host = host(&uri);
            let request = Request::get(uri.clone())
                .header(USER_AGENT, "Accordion")
                .body(Empty::new())
                .map_err(|err| err.to_string())?;
            let response =
                self.client.request(request).await.map_err(|err| {
                    format!("Accordion couldn't reach {host} ({})", innermost(&err))
                })?;
            let status = response.status();
            if status.is_redirection() {
                let next = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|location| location.to_str().ok())
                    .and_then(|location| resolve(&uri, location))
                    .ok_or_else(|| format!("{host} sent a redirect without a valid address"))?;
                first_redirect.get_or_insert_with(|| next.clone());
                uri = next;
                continue;
            }
            if status == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if !status.is_success() {
                return Err(format!("{host} answered with an error ({status})"));
            }
            return Ok(Some((response, first_redirect)));
        }
        Err(format!(
            "the download redirected more than {MAX_REDIRECTS} times"
        ))
    }
}

fn parse(url: &str) -> Result<Uri, String> {
    url.parse()
        .map_err(|_| format!("{url} isn't a web address"))
}

fn host(uri: &Uri) -> String {
    uri.host().unwrap_or("the update server").to_owned()
}

/// A `Location` header's address, which can be relative to `base`.
fn resolve(base: &Uri, location: &str) -> Option<Uri> {
    if location.starts_with('/') && !location.starts_with("//") {
        let scheme = base.scheme_str()?;
        let authority = base.authority()?;
        return format!("{scheme}://{authority}{location}").parse().ok();
    }
    let uri: Uri = location.parse().ok()?;
    (uri.scheme().is_some() && uri.authority().is_some()).then_some(uri)
}

/// The most specific reason in an error's chain, such as "connection
/// refused", rather than hyper's "client error (Connect)".
fn innermost(err: &(dyn std::error::Error + 'static)) -> String {
    let mut current = err;
    while let Some(source) = current.source() {
        current = source;
    }
    current.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_redirects() {
        let base: Uri = "https://github.com/a/b/releases/latest/download/SHA256SUMS"
            .parse()
            .unwrap();
        assert_eq!(
            resolve(&base, "/a/b/releases/download/v0.2.0/SHA256SUMS").unwrap(),
            "https://github.com/a/b/releases/download/v0.2.0/SHA256SUMS"
        );
        assert_eq!(
            resolve(&base, "https://objects.example/x?y=1").unwrap(),
            "https://objects.example/x?y=1"
        );
        assert!(resolve(&base, "//elsewhere.example/x").is_none());
        assert!(resolve(&base, "relative/path").is_none());
    }
}
