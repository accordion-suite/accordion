//! Other computers on the internet, for the modules that need them (Mail,
//! decision 44): looking up mail servers, changing the records of domains
//! at the server's DNS host, and connecting to send.
//!
//! Modules reach nothing themselves. Going through here puts each kind of
//! connection on the Network page (decision 11) and the health page.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use accordion_gateway::ServerName;
use accordion_gateway::certificates::Settings;
use accordion_gateway::dns::{DnsError, Provider};
use accordion_gateway::endpoint::{EndpointInput, EndpointPublisher, EndpointStatus};
use accordion_gateway::lookups::{self, Lookups};
use accordion_module::BoxFuture;
use accordion_module::internet::{LookupError, MailServer, Published, RecordsError};
use serde::Serialize;
use tokio::net::TcpStream;
use tokio::sync::watch;

use crate::connections::{LastView, millis};

/// Cloning it is cheap.
#[derive(Clone)]
pub struct Internet {
    lookups: Lookups,
    /// Set once the server serves its name.
    site: Arc<OnceLock<Site>>,
    /// The label a module wants an address record at, under the server's
    /// name.
    label: Arc<watch::Sender<Option<&'static str>>>,
    record: Arc<watch::Sender<EndpointStatus>>,
    published: Arc<watch::Sender<Published>>,
    sending: Arc<Mutex<Sending>>,
}

struct Site {
    name: ServerName,
    dns: Provider,
}

/// How connecting to other mail servers goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sending {
    last: Option<(SystemTime, bool)>,
    /// Since when none could be reached, if the last couldn't.
    failing_since: Option<SystemTime>,
}

impl Sending {
    fn note(&mut self, now: SystemTime, reached: bool) {
        self.last = Some((now, reached));
        self.failing_since = match reached {
            true => None,
            false => Some(self.failing_since.unwrap_or(now)),
        };
    }
}

impl Default for Internet {
    fn default() -> Self {
        Self {
            lookups: Lookups::default(),
            site: Arc::default(),
            label: Arc::new(watch::channel(None).0),
            record: Arc::default(),
            published: Arc::default(),
            sending: Arc::default(),
        }
    }
}

impl Internet {
    /// Starts looking after the address record modules ask for, now that
    /// the server has a name. It runs until `stopped` completes.
    pub fn start<S: Future<Output = ()>>(
        &self,
        settings: &Settings,
        stopped: S,
    ) -> Result<impl Future<Output = ()> + use<S>, String> {
        let dns = Provider::new(settings.provider, settings.token.clone())
            .map_err(|err| format!("Accordion couldn't set up the DNS provider: {err}"))?;
        let (input, inputs) = watch::channel(None);
        let publisher = EndpointPublisher::new(dns.clone(), inputs);
        let mut status = publisher.status();
        let name = settings.name.clone();
        let _ = self.site.set(Site {
            name: name.clone(),
            dns,
        });
        let internet = self.clone();
        Ok(async move {
            let mut label = internet.label.subscribe();
            let follow = async {
                loop {
                    let wanted = label.borrow_and_update().map(|label| EndpointInput {
                        name: format!("{label}.{name}"),
                        router_address: None,
                    });
                    input.send_if_modified(|current| {
                        let changed = *current != wanted;
                        *current = wanted;
                        changed
                    });
                    let record = status.borrow_and_update().clone();
                    internet.published.send_replace(Published {
                        name: record.name.clone(),
                        address: record.ipv4,
                        problem: record.problem.clone(),
                    });
                    internet.record.send_replace(record);
                    tokio::select! {
                        Ok(()) = label.changed() => {}
                        Ok(()) = status.changed() => {}
                        else => std::future::pending().await,
                    }
                }
            };
            tokio::select! {
                () = publisher.run(stopped) => {}
                () = follow => {}
            }
        })
    }

    fn sending(&self) -> Sending {
        *self.sending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How mail gets out, for the health page. `None` while no module sends
    /// any.
    pub fn health(&self) -> Option<MailHealth> {
        (*self.label.borrow())?;
        Some(MailHealth {
            record_problem: self.record.borrow().problem.clone(),
            failing_since: self.sending().failing_since,
        })
    }

    /// The connections, for the Network page, while a module sends mail.
    pub fn network(&self) -> Option<MailNetwork> {
        let label = (*self.label.borrow())?;
        let site = self.site.get()?;
        let record = self.record.borrow();
        Some(MailNetwork {
            name: format!("{label}.{}", site.name),
            record_host: site.dns.kind().api_host(),
            lookup_host: site.dns.kind().public_address_host(),
            record_last: record.last_attempt.map(|at| LastView {
                at: millis(at),
                ok: record.problem.is_none(),
                problem: record.problem.clone(),
            }),
            sending_last: self.sending().last.map(|(at, ok)| LastView {
                at: millis(at),
                ok,
                problem: None,
            }),
        })
    }
}

/// How mail gets out, as of now.
pub struct MailHealth {
    pub record_problem: Option<String>,
    pub failing_since: Option<SystemTime>,
}

/// How long other mail servers can't be reached before it's worth telling
/// an admin. One that's down is nothing to do with this server.
pub const FAILING_FOR: Duration = Duration::from_secs(60 * 60);

/// Sending mail's connections, for the Network page.
#[derive(Serialize)]
pub struct MailNetwork {
    /// The name other servers know this one by, such as
    /// `mail.home.example.com`.
    name: String,
    record_host: &'static str,
    lookup_host: &'static str,
    record_last: Option<LastView>,
    /// Since the server started.
    sending_last: Option<LastView>,
}

fn looked_up<T>(found: Result<T, lookups::LookupError>) -> Result<T, LookupError> {
    found.map_err(|err| match err {
        lookups::LookupError::NoName => LookupError::NoName,
        lookups::LookupError::NoRecord => LookupError::NoRecord,
        lookups::LookupError::Failed(why) => LookupError::Failed(why),
    })
}

impl accordion_module::Internet for Internet {
    fn dns_host(&self) -> Option<&'static str> {
        use accordion_gateway::dns::ProviderKind;
        Some(match self.site.get()?.dns.kind() {
            ProviderKind::Desec => "deSEC",
            ProviderKind::Cloudflare => "Cloudflare",
        })
    }

    fn records(&self, name: &str) -> BoxFuture<Result<Vec<String>, RecordsError>> {
        let (site, name) = (self.site.clone(), name.to_owned());
        Box::pin(async move {
            let site = site.get().ok_or(RecordsError::NotManaged)?;
            match site.dns.txt_records(&name).await {
                Ok(found) => Ok(found),
                // Another domain, which an admin can let the token change.
                Err(DnsError::NoZone { .. } | DnsError::Forbidden { .. }) => {
                    Err(RecordsError::NotManaged)
                }
                Err(err) => Err(RecordsError::Failed(err.to_string())),
            }
        })
    }

    fn set_records(&self, name: &str, values: Vec<String>) -> BoxFuture<Result<(), RecordsError>> {
        let (site, name) = (self.site.clone(), name.to_owned());
        Box::pin(async move {
            let site = site.get().ok_or(RecordsError::NotManaged)?;
            match site.dns.set_txt_records(&name, &values).await {
                Ok(()) => {
                    tracing::info!(%name, "changed a domain's TXT records");
                    Ok(())
                }
                Err(DnsError::NoZone { .. }) => Err(RecordsError::NotManaged),
                Err(err) => Err(RecordsError::Failed(err.to_string())),
            }
        })
    }

    fn publish(&self, label: Option<&'static str>) {
        self.label.send_if_modified(|current| {
            let changed = *current != label;
            *current = label;
            changed
        });
    }

    fn published(&self) -> watch::Receiver<Published> {
        self.published.subscribe()
    }

    fn texts(&self, name: &str) -> BoxFuture<Result<Vec<String>, LookupError>> {
        let (lookups, name) = (self.lookups.clone(), name.to_owned());
        Box::pin(async move { looked_up(lookups.texts_now(&name).await) })
    }

    fn mail_servers(&self, domain: &str) -> BoxFuture<Result<Vec<MailServer>, LookupError>> {
        let (lookups, domain) = (self.lookups.clone(), domain.to_owned());
        Box::pin(async move {
            let found = looked_up(lookups.mail_servers(&domain).await)?;
            Ok(found
                .into_iter()
                .map(|(preference, host)| MailServer { preference, host })
                .collect())
        })
    }

    fn addresses(&self, host: &str) -> BoxFuture<Result<Vec<IpAddr>, LookupError>> {
        let (lookups, host) = (self.lookups.clone(), host.to_owned());
        Box::pin(async move { looked_up(lookups.addresses(&host).await) })
    }

    fn names(&self, address: IpAddr) -> BoxFuture<Result<Vec<String>, LookupError>> {
        let lookups = self.lookups.clone();
        Box::pin(async move { looked_up(lookups.names(address).await) })
    }

    fn connect(&self, to: SocketAddr) -> BoxFuture<io::Result<TcpStream>> {
        let sending = self.sending.clone();
        Box::pin(async move {
            // Noted as failed until it works, since whoever asked gives up
            // by dropping this.
            let note = |reached| {
                sending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .note(SystemTime::now(), reached);
            };
            note(false);
            let stream = TcpStream::connect(to).await?;
            note(true);
            Ok(stream)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_since_when_nothing_can_be_reached() {
        let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let mut sending = Sending::default();
        sending.note(at(1), false);
        sending.note(at(5), false);
        assert_eq!(sending.failing_since, Some(at(1)));
        assert_eq!(sending.last, Some((at(5), false)));
        sending.note(at(6), true);
        assert_eq!(sending.failing_since, None);
    }
}
