//! Other computers on the internet, for the modules that need them (Mail,
//! decision 44): looking up mail servers, changing the records of domains
//! at the server's DNS host, connecting to send, listening on port 25 for
//! mail from other servers, and on ports 993, 465, and 587 for mail apps on the home
//! network.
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
use accordion_gateway::port_mapping::{Forward, PortMapper, PortStatus, Protocol};
use accordion_module::BoxFuture;
use accordion_module::internet::{
    AppService, AppVisit, AppsListening, Arrival, Connection, Dane, Encrypt, FetchError, Fetched,
    LookupError, MailServer, Published, Receiving, RecordsError, Tlsa,
};
use serde::Serialize;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsAcceptor;

use crate::connections::{LastView, millis};
use crate::web_fetch::WebFetcher;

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
    /// Where connections to port 25 go, while a module listens.
    arrivals: Arc<watch::Sender<Option<mpsc::Sender<Arrival>>>>,
    receiving: Arc<watch::Sender<Receiving>>,
    /// Where mail apps' connections go, while a module takes them.
    visits: Arc<watch::Sender<Option<mpsc::Sender<AppVisit>>>>,
    apps: Arc<watch::Sender<AppsListening>>,
    /// When mail last came, since the server started.
    last_arrival: Arc<Mutex<Option<SystemTime>>>,
    /// Made when a module first fetches something.
    fetcher: Arc<OnceLock<Result<WebFetcher, String>>>,
    /// When a picture was last fetched, and whether it came.
    last_fetch: Arc<Mutex<Option<(SystemTime, bool)>>>,
    /// The same for a domain's policy, such as its MTA-STS one.
    last_policy: Arc<Mutex<Option<(SystemTime, bool)>>>,
}

/// The port other mail servers deliver to.
const MAIL_PORT: u16 = 25;

/// How long a mail app has to start encryption.
const HANDSHAKE: Duration = Duration::from_secs(30);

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
            arrivals: Arc::new(watch::channel(None).0),
            receiving: Arc::default(),
            visits: Arc::new(watch::channel(None).0),
            apps: Arc::default(),
            last_arrival: Arc::default(),
            fetcher: Arc::default(),
            last_fetch: Arc::default(),
            last_policy: Arc::default(),
        }
    }
}

impl Internet {
    /// Starts looking after the address record modules ask for, and
    /// listening for mail while a module wants it, now that the server has
    /// a name. Encryption on port 25 uses `tls`, the server's own. It runs
    /// until `stopped` completes. `listen` is where mail comes in: port 25,
    /// unless a developer chose another with `ACCORDION_MAIL_LISTEN`.
    /// `apps` is where mail apps connect.
    pub fn start<S: Future<Output = ()>>(
        &self,
        settings: &Settings,
        tls: Arc<rustls::ServerConfig>,
        listen: SocketAddr,
        apps: AppPorts,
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
                () = internet.listen(listen, encrypt(tls.clone())) => {}
                () = internet.listen_apps(apps, encrypt(tls)) => {}
            }
        })
    }

    /// Listens on `listen` while a module wants mail, with the router
    /// forwarding port 25 to it.
    async fn listen(&self, listen: SocketAddr, encrypt: Encrypt) {
        let (forward, forwards) = watch::channel(None);
        let mapper = PortMapper::new(Protocol::Tcp, forwards);
        let mut router = mapper.status();
        let mut wanted = self.arrivals.subscribe();
        let receiving = async {
            loop {
                let Ok(arrivals) = wanted
                    .wait_for(Option::is_some)
                    .await
                    .map(|arrivals| arrivals.clone())
                else {
                    return;
                };
                let Some(arrivals) = arrivals else { continue };
                // Listening on [::] takes IPv4 too, but fails where IPv6 is
                // turned off.
                let bound = match TcpListener::bind(listen).await {
                    Err(_) if listen.ip() == IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED) => {
                        TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, listen.port())).await
                    }
                    bound => bound,
                };
                let listener = match bound {
                    Ok(listener) => listener,
                    Err(err) => {
                        let problem = format!(
                            "Accordion couldn't listen for mail on port {}: {err}. Stop the \
                             program using it, then restart Accordion.",
                            listen.port()
                        );
                        tracing::warn!("{problem}");
                        self.receiving.send_replace(Receiving {
                            port: None,
                            forwarded: None,
                            problem: Some(problem),
                        });
                        let _ = wanted.wait_for(Option::is_none).await;
                        self.receiving.send_replace(Receiving::default());
                        continue;
                    }
                };
                tracing::info!(%listen, "listening for mail");
                // A developer's own port stays off the router.
                if listen.port() == MAIL_PORT {
                    forward.send_replace(Some(Forward {
                        internal: listen.port(),
                        external: MAIL_PORT,
                    }));
                }
                let accepting = async {
                    loop {
                        let Ok((stream, from)) = listener.accept().await else {
                            continue;
                        };
                        let from = SocketAddr::new(from.ip().to_canonical(), from.port());
                        *self
                            .last_arrival
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = Some(SystemTime::now());
                        let arrival = Arrival {
                            stream,
                            from,
                            encrypt: Some(encrypt.clone()),
                        };
                        if let Err(mpsc::error::TrySendError::Full(arrival)) =
                            arrivals.try_send(arrival)
                        {
                            let mut stream = arrival.stream;
                            tokio::spawn(async move {
                                let _ = stream
                                    .write_all(b"421 4.7.0 Too busy, try again later\r\n")
                                    .await;
                            });
                        }
                    }
                };
                let following = async {
                    loop {
                        let status = router.borrow_and_update().clone();
                        self.receiving.send_replace(Receiving {
                            port: Some(listen.port()),
                            forwarded: forwarded(&status),
                            problem: status.problem.clone(),
                        });
                        if router.changed().await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    }
                };
                tokio::select! {
                    () = accepting => {}
                    () = following => {}
                    _ = wanted.wait_for(Option::is_none) => {}
                }
                tracing::info!("stopped listening for mail");
                forward.send_replace(None);
                self.receiving.send_replace(Receiving::default());
            }
        };
        tokio::join!(mapper.run(std::future::pending()), receiving);
    }

    /// Listens on `ports` while a module takes mail apps, encrypting each
    /// connection before handing it over, or on port 587 when the app asks.
    /// The router forwards none of them.
    async fn listen_apps(&self, ports: AppPorts, encrypt: Encrypt) {
        let mut wanted = self.visits.subscribe();
        loop {
            let Ok(visits) = wanted
                .wait_for(Option::is_some)
                .await
                .map(|visits| visits.clone())
            else {
                return;
            };
            let Some(visits) = visits else { continue };
            let mut listeners = Vec::new();
            let mut problems = Vec::new();
            for (port, address) in [
                (AppPort::Imap, ports.imap),
                (AppPort::Smtps, ports.smtps),
                (AppPort::Submission, ports.submission),
            ] {
                match bind(address).await {
                    Ok(listener) => listeners.push((port, address.port(), listener)),
                    Err(err) => {
                        let problem = format!(
                            "Accordion couldn't listen for mail apps on port {}: {err}. Stop \
                             the program using it, then restart Accordion.",
                            address.port()
                        );
                        tracing::warn!("{problem}");
                        problems.push(problem);
                    }
                }
            }
            let listening = |port| {
                listeners
                    .iter()
                    .find(|(one, _, _)| *one == port)
                    .map(|(_, number, _)| *number)
            };
            self.apps.send_replace(AppsListening {
                imap: listening(AppPort::Imap),
                smtps: listening(AppPort::Smtps),
                submission: listening(AppPort::Submission),
                problem: problems.into_iter().next(),
            });
            if !listeners.is_empty() {
                tracing::info!(?ports, "listening for mail apps");
            }
            // Dropping them stops them.
            let mut accepting = tokio::task::JoinSet::new();
            for (port, _, listener) in listeners {
                let (encrypt, visits) = (encrypt.clone(), visits.clone());
                accepting.spawn(async move {
                    loop {
                        let Ok((stream, from)) = listener.accept().await else {
                            continue;
                        };
                        let from = SocketAddr::new(from.ip().to_canonical(), from.port());
                        // Each handshake on its own, so a slow one holds up
                        // nobody else.
                        let visit = app_visit(port, stream, from, encrypt.clone(), visits.clone());
                        tokio::spawn(visit);
                    }
                });
            }
            let running = async {
                match accepting.is_empty() {
                    true => std::future::pending().await,
                    false => accepting.join_next().await,
                }
            };
            tokio::select! {
                _ = running => {}
                _ = wanted.wait_for(Option::is_none) => {}
            }
            tracing::info!("stopped listening for mail apps");
            self.apps.send_replace(AppsListening::default());
        }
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
            receiving: self
                .arrivals
                .borrow()
                .is_some()
                .then(|| self.receiving.borrow().clone()),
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
            receiving: self.arrivals.borrow().is_some().then(|| {
                let receiving = self.receiving.borrow();
                ReceivingNetwork {
                    port: receiving.port,
                    forwarded: receiving.forwarded,
                    problem: receiving.problem.clone(),
                    last_at: self
                        .last_arrival
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .map(millis),
                }
            }),
            fetch_last: last_view(&self.last_fetch),
            policy_last: last_view(&self.last_policy),
        })
    }
}

fn last_view(last: &Mutex<Option<(SystemTime, bool)>>) -> Option<LastView> {
    last.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .map(|(at, ok)| LastView {
            at: millis(at),
            ok,
            problem: None,
        })
}

/// Whether the router forwards port 25, once it's said.
fn forwarded(status: &PortStatus) -> Option<bool> {
    match &status.mapping {
        Some(mapping) => Some(mapping.external_port == MAIL_PORT),
        None if status.problem.is_some() || status.no_answer => Some(false),
        None => None,
    }
}

/// Where mail apps connect: 993 for IMAP, 465 for sending encrypted from
/// the start, and 587 for sending with STARTTLS, unless a developer chose
/// others.
#[derive(Clone, Copy, Debug)]
pub struct AppPorts {
    pub imap: SocketAddr,
    pub smtps: SocketAddr,
    pub submission: SocketAddr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppPort {
    Imap,
    Smtps,
    Submission,
}

/// Listens on `address`. [::] takes IPv4 too, but fails where IPv6 is
/// turned off, so IPv4 alone is tried then.
async fn bind(address: SocketAddr) -> std::io::Result<TcpListener> {
    match TcpListener::bind(address).await {
        Err(_) if address.ip() == IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED) => {
            TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, address.port())).await
        }
        bound => bound,
    }
}

/// Hands a mail app's connection to the module, encrypted first except on
/// port 587, where encryption starts when the app asks.
async fn app_visit(
    port: AppPort,
    stream: TcpStream,
    from: SocketAddr,
    encrypt: Encrypt,
    visits: mpsc::Sender<AppVisit>,
) {
    let visit = match port {
        AppPort::Submission => AppVisit {
            service: AppService::Submission,
            stream: Box::new(stream),
            from,
            encrypted: None,
            starttls: Some(encrypt),
        },
        AppPort::Imap | AppPort::Smtps => {
            let Ok(Ok((stream, version))) =
                tokio::time::timeout(HANDSHAKE, encrypt(Box::new(stream))).await
            else {
                return;
            };
            AppVisit {
                service: match port {
                    AppPort::Imap => AppService::Imap,
                    _ => AppService::Submission,
                },
                stream,
                from,
                encrypted: Some(version),
                starttls: None,
            }
        }
    };
    if let Err(mpsc::error::TrySendError::Full(visit)) = visits.try_send(visit) {
        let busy: &[u8] = match visit.service {
            AppService::Imap => b"* BYE Too busy, try again later\r\n",
            AppService::Submission => b"421 4.7.0 Too busy, try again later\r\n",
        };
        let mut stream = visit.stream;
        let _ = stream.write_all(busy).await;
    }
}

/// Encryption with the server's certificate, without HTTP's protocol
/// names.
fn encrypt(tls: Arc<rustls::ServerConfig>) -> Encrypt {
    let mut config = (*tls).clone();
    config.alpn_protocols.clear();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    Arc::new(move |stream: Box<dyn Connection>| {
        let acceptor = acceptor.clone();
        Box::pin(async move {
            let secured = acceptor.accept(stream).await?;
            let version = match secured.get_ref().1.protocol_version() {
                Some(rustls::ProtocolVersion::TLSv1_3) => "TLSv1.3",
                Some(rustls::ProtocolVersion::TLSv1_2) => "TLSv1.2",
                _ => "TLS",
            };
            let secured: Box<dyn Connection> = Box::new(secured);
            Ok((secured, version.to_owned()))
        })
    })
}

/// How mail gets out, as of now.
pub struct MailHealth {
    pub record_problem: Option<String>,
    pub failing_since: Option<SystemTime>,
    /// How listening for mail goes, while a module wants it.
    pub receiving: Option<Receiving>,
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
    /// Mail from other servers, while there's a domain to take it for.
    receiving: Option<ReceivingNetwork>,
    /// Pictures fetched for someone reading a message, since the server
    /// started.
    fetch_last: Option<LastView>,
    /// Policies fetched from domains mail goes to, such as their MTA-STS
    /// ones, since the server started.
    policy_last: Option<LastView>,
}

/// Listening for mail, for the Network page.
#[derive(Serialize)]
pub struct ReceivingNetwork {
    /// The port the server listens on, while it does.
    port: Option<u16>,
    /// Whether the router forwards port 25, once it's said.
    forwarded: Option<bool>,
    problem: Option<String>,
    /// When another server last connected, since the server started.
    last_at: Option<u64>,
}

fn servers(found: Vec<(u16, String)>) -> Result<Vec<MailServer>, LookupError> {
    Ok(found
        .into_iter()
        .map(|(preference, host)| MailServer { preference, host })
        .collect())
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

    fn lookup_texts(&self, name: &str) -> BoxFuture<Result<Vec<String>, LookupError>> {
        let (lookups, name) = (self.lookups.clone(), name.to_owned());
        Box::pin(async move { looked_up(lookups.texts(&name).await) })
    }

    fn mail_servers(&self, domain: &str) -> BoxFuture<Result<Vec<MailServer>, LookupError>> {
        let (lookups, domain) = (self.lookups.clone(), domain.to_owned());
        Box::pin(async move { servers(looked_up(lookups.mail_servers(&domain).await)?) })
    }

    fn mail_servers_now(&self, domain: &str) -> BoxFuture<Result<Vec<MailServer>, LookupError>> {
        let (lookups, domain) = (self.lookups.clone(), domain.to_owned());
        Box::pin(async move { servers(looked_up(lookups.mail_servers_now(&domain).await)?) })
    }

    fn mail_records(&self, domain: &str) -> BoxFuture<Result<Vec<MailServer>, RecordsError>> {
        let (site, domain) = (self.site.clone(), domain.to_owned());
        Box::pin(async move {
            let site = site.get().ok_or(RecordsError::NotManaged)?;
            match site.dns.mx_records(&domain).await {
                Ok(found) => servers(found).map_err(|_| RecordsError::NotManaged),
                Err(DnsError::NoZone { .. } | DnsError::Forbidden { .. }) => {
                    Err(RecordsError::NotManaged)
                }
                Err(err) => Err(RecordsError::Failed(err.to_string())),
            }
        })
    }

    fn set_mail_records(
        &self,
        domain: &str,
        servers: Vec<MailServer>,
    ) -> BoxFuture<Result<(), RecordsError>> {
        let (site, domain) = (self.site.clone(), domain.to_owned());
        Box::pin(async move {
            let site = site.get().ok_or(RecordsError::NotManaged)?;
            let records: Vec<(u16, String)> = servers
                .into_iter()
                .map(|server| (server.preference, server.host))
                .collect();
            match site.dns.set_mx_records(&domain, &records).await {
                Ok(()) => {
                    tracing::info!(%domain, "changed a domain's MX records");
                    Ok(())
                }
                Err(DnsError::NoZone { .. }) => Err(RecordsError::NotManaged),
                Err(err) => Err(RecordsError::Failed(err.to_string())),
            }
        })
    }

    fn receive(&self, arrivals: Option<mpsc::Sender<Arrival>>) {
        self.arrivals.send_if_modified(|current| {
            let changed = current.is_some() != arrivals.is_some();
            *current = arrivals;
            changed
        });
    }

    fn receiving(&self) -> watch::Receiver<Receiving> {
        self.receiving.subscribe()
    }

    fn serve_apps(&self, visits: Option<mpsc::Sender<AppVisit>>) {
        self.visits.send_if_modified(|current| {
            let changed = current.is_some() != visits.is_some();
            *current = visits;
            changed
        });
    }

    fn apps(&self) -> watch::Receiver<AppsListening> {
        self.apps.subscribe()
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

    fn dane(&self, domain: &str, host: &str) -> BoxFuture<Result<Dane, LookupError>> {
        let lookups = self.lookups.clone();
        let (domain, host) = (domain.to_owned(), host.to_owned());
        Box::pin(async move {
            Ok(match looked_up(lookups.dane(&domain, &host).await)? {
                lookups::Dane::None => Dane::None,
                lookups::Dane::Records(records) => Dane::Records(
                    records
                        .into_iter()
                        .map(|tlsa| Tlsa {
                            usage: tlsa.usage,
                            selector: tlsa.selector,
                            matching: tlsa.matching,
                            data: tlsa.data,
                        })
                        .collect(),
                ),
            })
        })
    }

    fn fetch(&self, address: &str, max: usize) -> BoxFuture<Result<Fetched, FetchError>> {
        self.fetch_as(address, max, false)
    }

    fn fetch_exactly(&self, address: &str, max: usize) -> BoxFuture<Result<Fetched, FetchError>> {
        self.fetch_as(address, max, true)
    }
}

impl Internet {
    fn fetch_as(
        &self,
        address: &str,
        max: usize,
        exactly: bool,
    ) -> BoxFuture<Result<Fetched, FetchError>> {
        let fetcher = self
            .fetcher
            .get_or_init(|| WebFetcher::new(self.lookups.clone(), self.published.subscribe()))
            .clone();
        let last = match exactly {
            true => self.last_policy.clone(),
            false => self.last_fetch.clone(),
        };
        let address = address.to_owned();
        Box::pin(async move {
            let fetcher = fetcher.map_err(FetchError::Failed)?;
            let fetched = match exactly {
                true => fetcher.fetch_exactly(&address, max).await,
                false => fetcher.fetch(&address, max).await,
            };
            // An address that isn't public was never tried.
            if fetched != Err(FetchError::NotPublic) {
                *last.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((SystemTime::now(), fetched.is_ok()));
            }
            fetched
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
