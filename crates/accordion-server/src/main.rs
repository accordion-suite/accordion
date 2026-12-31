use std::error::Error;
use std::io::{self, BufRead, IsTerminal, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use accordion_core::backup::{self, Backup};
use accordion_core::coedit::{self, CoEditing};
use accordion_core::db::Database;
use accordion_core::events::{Action, Actor, Events, NewEvent};
use accordion_core::identity::{AppPasswords, Identity, NewUser};
use accordion_core::live::Live;
use accordion_core::storage::Storage;
use accordion_core::takeout::{self, Imports, Takeout};
use accordion_core::texts::{self, Texts};
use accordion_core::thumbnails::{self, Thumbnails, Tools};
use accordion_core::time_zone::TimeZones;
use accordion_core::transcripts::{self, Transcripts};
use accordion_gateway::ServerName;
use accordion_gateway::address::{AddressPublisher, AddressSource};
use accordion_gateway::certificates::{Authority, Renewer, Settings};
use accordion_gateway::dns::{Provider, ProviderKind};
use accordion_gateway::local_name::{LOCAL_NAME, LocalName, LocalNameStatus};
use accordion_gateway::redirect::redirect_to_https;
use accordion_gateway::tls::{self, CertStore};
use accordion_module::{Services, Stopping};
use accordion_server::before_update;
use accordion_server::connections::Switches;
use accordion_server::health::{Health, NameHealth, OcrHealth, TranscriptHealth};
use accordion_server::link_sharing::{self, LinkSharing, Site as LinkSite};
use accordion_server::network::AdminAccess;
use accordion_server::remote::{RemoteAccess, Site as RemoteSite};
use accordion_server::server_name::ServerNames;
use accordion_server::setup::{self, SETUP_CODE_FILE, Setup, SetupOptions};
use accordion_server::transcripts as transcripts_setup;
use accordion_server::updates::{UpdateSource, UpdatedBy, Updates};
use accordion_server::web::WebApp;
use accordion_server::{AppState, Site, modules, router};
use accordion_types::Role;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing_subscriber::EnvFilter;

const USAGE: &str = "\
Usage:
  accordion                                    Start the server. Until it has an
                                               owner, it serves the setup wizard
                                               at http://accordion.local.
  accordion setup-code                         Show the setup wizard's code
  accordion create-owner <username> <name>     Create the owner account
  accordion reset-owner-password               Make a link for the owner to
                                               choose a new password
  accordion set-name <name> <dns-provider>     Set the server's name and get its
                                               certificate. The DNS provider is
                                               desec or cloudflare. Add --staging
                                               to test with a certificate that
                                               browsers don't trust.

Settings, from environment variables:
  ACCORDION_DATA_DIR      Where Accordion keeps its data (default: ./data)
  ACCORDION_LISTEN        Address for plain HTTP, used for development when
                          there's an owner but no name (default: 127.0.0.1:8080)
  ACCORDION_HTTPS_LISTEN  Address for HTTPS once a name is set (default: port 443)
  ACCORDION_HTTP_LISTEN   Address for the setup wizard, and then for the
                          redirect to HTTPS (default: port 80)
  ACCORDION_SETUP_WINDOW  on lets the setup wizard skip the setup code for 30
                          minutes after the server starts, for a server with
                          no screen (default: off)
  ACCORDION_CERTIFICATE_AUTHORITY
                          lets-encrypt, or lets-encrypt-staging for test
                          certificates that browsers don't trust
                          (default: lets-encrypt)
  ACCORDION_ADDRESS       The address to point the server's name at: auto, off,
                          or an address such as 192.168.1.20 (default: auto,
                          or off in a container)
  ACCORDION_ADMIN_ACCESS  home-network lets only devices on the home network
                          or VPN open the setup and admin pages. Use anywhere
                          for a server with no home network, such as a rented
                          one (default: home-network)
  ACCORDION_LINKS_LISTEN  Address for link sharing's pages, which the router
                          forwards to while link sharing is on
                          (default: port 8443)
  ACCORDION_LOCAL_NAME    on announces accordion.local on the home network,
                          where people find the setup wizard and, later, the
                          redirect to the server's name (default: on)
  ACCORDION_REMOTE_PORT   The UDP port remote access offers until an admin
                          chooses one in Settings (default: 51820)
  ACCORDION_RESTIC        The full path to restic, the program that makes
                          backups (default: restic next to accordion, or on
                          PATH)
  ACCORDION_UPDATED_BY    accordion installs updates from Settings, or with the
                          install command. umbrel leaves them to umbrelOS's App
                          Store (default: accordion)
  ACCORDION_UPDATE_URL    Where to look for updates, for trying a test release.
                          Releases still have to be signed with the release
                          key (default: GitHub's newest release)
  ACCORDION_WEB_DIR       A build of the web app to serve, such as
                          accordion-web's dist folder during development
                          (default: /usr/lib/accordion/web)
  ACCORDION_WORKERS       The socket of the worker service, which runs the
                          programs that read people's files, each job as a user
                          of its own. Without it, Accordion runs them itself,
                          which needs Landlock (default: none)
  RUST_LOG                Log detail, such as info or debug (default: info)";

fn main() -> ExitCode {
    // The sandbox launcher that workers run in (decision 14). It's handled
    // before the async runtime starts, so the launcher has one thread when
    // it shuts itself in and runs the worker. Accordion runs it itself, so
    // the usage doesn't list it.
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(command) if command == "sandbox" => {
            let code = accordion_sandbox::launch(args);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
        // The worker service (decision 29), which systemd or a container
        // starts beside the server. It needs no async runtime.
        Some(command) if command == "workers" => return run_workers(),
        // Reads an Office file's text, inside the sandbox (decision 20).
        Some(command) if command == texts::office::COMMAND => {
            let code = texts::office::main(args, texts::MAX_TEXT);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
        // Reads an e-book's cover and details, inside the sandbox (decision
        // 26).
        Some(command) if command == thumbnails::book::COMMAND => {
            let code = thumbnails::book::main(args);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
        // Reads a file someone opens with Docs, inside the sandbox
        // (decision 30).
        Some(command) if command == accordion_docs::import::COMMAND => {
            let code = accordion_docs::import::main(args);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
        // Reads, shows, and takes files out of a message, inside the sandbox
        // (decision 44).
        Some(command)
            if command
                .to_str()
                .is_some_and(|command| accordion_mail::COMMANDS.contains(&command)) =>
        {
            let code = accordion_mail::answer(&command, args).unwrap_or(1);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
        // Reads Google Takeout's archives, inside the sandbox (decision 34),
        // with every module's products, so a plan doesn't depend on which
        // are on. The server tells it which to use.
        Some(command) if command == takeout::COMMAND => {
            let modules = modules::all();
            let products: Vec<_> = modules
                .iter()
                .flat_map(|module| module.takeout_products().iter().copied())
                .collect();
            let code = takeout::reader::main(args, &products);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
        _ => {}
    }
    run()
}

#[tokio::main]
async fn run() -> ExitCode {
    tracing_subscriber::fmt()
        // Colors only on a terminal, so logs in files and journald stay plain.
        .with_ansi(io::stdout().is_terminal())
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => match serve().await {
            Ok(Served::Stopped) => Ok(()),
            Ok(Served::Restored) => Err(start_again()),
            Err(err) => Err(err),
        },
        ["setup-code"] => show_setup_code(),
        ["create-owner", username, display_name] => create_owner(username, display_name).await,
        ["reset-owner-password"] => reset_owner_password().await,
        ["set-name", name, provider] => set_name(name, provider, Authority::LetsEncrypt).await,
        ["set-name", name, provider, "--staging"] => {
            set_name(name, provider, Authority::LetsEncryptStaging).await
        }
        ["--help" | "-h" | "help"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

/// How the server stopped.
enum Served {
    Stopped,
    /// The setup wizard restored a backup, which the server opens when it
    /// starts again.
    Restored,
}

async fn serve() -> Result<Served, Box<dyn Error>> {
    let data_dir = data_dir()?;
    // Before anything opens the database, which a restore replaces.
    let restored = backup::apply_restore(&data_dir).map_err(|err| {
        format!(
            "Accordion couldn't finish restoring the backup into {}: {err}. Check that the \
             disk has space, then start Accordion again.",
            data_dir.display()
        )
    })?;
    if restored {
        let _ = std::fs::remove_file(data_dir.join(SETUP_CODE_FILE));
        tracing::info!("finished restoring the backup");
    }
    let db = open_database(&data_dir).await?;
    let identity = Identity::new(db.clone()).await?;
    let storage = Storage::open(db.clone(), identity.clone(), &data_dir.join("storage")).await?;
    let events = Events::open(db.clone()).await?;
    let live = Live::new(db.clone(), &identity);
    if restored {
        events
            .record(Actor::SERVER, NewEvent::new(Action::BackupRestored))
            .await?;
    }
    let backup = Backup::open(db.clone(), storage.clone(), &data_dir, restic_program()?).await?;
    let updates = Updates::open(
        db.clone(),
        UpdateSource::from_env()?,
        env!("CARGO_PKG_VERSION").parse()?,
        &data_dir,
    )
    .await?;
    let switches = Switches::open(db.clone()).await?;
    let remote = RemoteAccess::open(db.clone(), identity.clone())
        .await?
        .with_default_port(remote_port()?);
    let link_sharing = LinkSharing::open(db.clone()).await?;
    let server_names = ServerNames::open(db.clone()).await?;
    let time_zones = TimeZones::open(db.clone()).await?;
    // Workers run in a sandbox that this program sets up (decision 14),
    // through the worker service when there is one (decision 29).
    let workers = workers(&data_dir)?;
    let thumbnails = Thumbnails::open(
        db.clone(),
        storage.clone(),
        &data_dir,
        Tools {
            workers: workers.clone(),
            ..Tools::installed(std::env::current_exe()?)
        },
    )
    .await?;
    // Words in scans and pictures (decision 42) are read in the languages
    // an admin chooses, which download like the speech models.
    let (ocr_url, ocr_over_http) = accordion_server::ocr::languages_url()?;
    let texts = Texts::open(
        db.clone(),
        storage.clone(),
        thumbnails.clone(),
        &data_dir,
        texts::Tools {
            workers: workers.clone(),
            download: Some(Arc::new(transcripts_setup::ModelDownload::new(
                ocr_over_http,
            )?)),
            ocr_url: ocr_url.clone(),
            ..texts::Tools::installed(std::env::current_exe()?)
        },
    )
    .await?;
    // Transcribing voice memos (decision 33), off until an admin turns it
    // on, which downloads the speech model.
    let (models_url, models_over_http) = transcripts_setup::models_url()?;
    let installed = transcripts::Tools::installed(std::env::current_exe()?);
    let transcripts = Transcripts::open(
        db.clone(),
        storage.clone(),
        &data_dir,
        transcripts::Tools {
            workers: workers.clone(),
            whisper: transcripts_setup::whisper_program().unwrap_or(installed.whisper.clone()),
            ..installed
        },
        Some(Arc::new(transcripts_setup::ModelDownload::new(
            models_over_http,
        )?)),
        &models_url,
    )
    .await?;
    // Imports from Google Takeout (decision 34): a sandboxed copy of this
    // program reads the archives, and each module stores its products.
    let takeout_scratch = data_dir.join("takeout");
    std::fs::create_dir_all(&takeout_scratch)?;
    let imports = Imports::open(
        db.clone(),
        storage.clone(),
        events.clone(),
        Takeout::new(
            takeout::Tools {
                workers,
                ..takeout::Tools::installed(std::env::current_exe()?)
            },
            takeout_scratch,
        ),
    )
    .await?
    .with_time_zones(time_zones.clone());
    // Files modules download once an admin turns them on, such as Docs'
    // font pack (decision 43).
    let packs = accordion_server::packs::open(db.clone(), &data_dir).await?;
    let web = WebApp::from_env()?;
    match &web {
        Some(web) => tracing::info!("serving the web app from {}", web.dir().display()),
        None => tracing::info!("this server doesn't have the web app"),
    }
    let gateway_dir = gateway_dir(&data_dir);
    let has_owner = identity.has_owner().await?;
    let settings = Settings::load(&gateway_dir)?;

    let (stop, stopped) = watch::channel(false);
    let stop = Arc::new(stop);
    let signal_stop = Arc::clone(&stop);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = signal_stop.send(true);
    });
    let until_stopped = || {
        let mut stopped = stopped.clone();
        async move {
            let _ = stopped.wait_for(|&stopped| stopped).await;
        }
    };

    let internet = accordion_server::internet::Internet::default();

    // Upkeep starts by rebuilding the plain view of everyone's files, in
    // case the server stopped partway through a change.
    let health = Health {
        storage: Some(storage.status()),
        backup: Some(backup.status()),
        updates: Some(updates.status()),
        web: web.clone(),
        thumbnails: Some(thumbnails.status()),
        search: Some(texts.status()),
        remote: Some(remote.clone()),
        internet: Some(internet.clone()),
        link_sharing: Some(link_sharing.clone()),
        transcripts: Some(TranscriptHealth {
            status: transcripts.status(),
            host: transcripts_setup::models_host(&models_url),
        }),
        ocr: Some(OcrHealth {
            status: texts.ocr_status(),
            host: transcripts_setup::models_host(&ocr_url),
        }),
        packs: Some(packs.clone()),
        ..Health::default()
    };
    let mut background = JoinSet::new();
    background.spawn(storage.clone().maintain(until_stopped()));
    background.spawn(backup.clone().maintain(time_zones.clone(), until_stopped()));
    background.spawn(updates.clone().run(Some(backup.status()), until_stopped()));
    background.spawn(thumbnails.clone().run(until_stopped()));
    background.spawn(texts.clone().run(until_stopped()));
    background.spawn(transcripts.clone().run(until_stopped()));
    background.spawn(events.clone().maintain(until_stopped()));
    background.spawn(identity.clone().maintain(until_stopped()));
    // Ends every stream when the server stops, so clients reconnect to the
    // next one as soon as it's up, and serving can stop without waiting.
    background.spawn(live.clone().run(until_stopped()));
    // Co-editing saves every open document before the server stops.
    let coediting = CoEditing::open(
        db.clone(),
        storage.clone(),
        identity.clone(),
        coedit::Timing::default(),
    )
    .await?;
    let saving = coediting.clone();
    let stopping_coediting = until_stopped();
    background.spawn(async move {
        stopping_coediting.await;
        saving.stop().await;
    });
    // Setup in this run gives the server its address later on.
    let (address_known, server_address) =
        watch::channel(settings.as_ref().map(|settings| settings.name.to_string()));
    let modules = modules::start(
        modules::all(),
        &Services {
            db,
            coediting,
            identity: identity.clone(),
            storage: storage.clone(),
            thumbnails: thumbnails.clone(),
            texts: texts.clone(),
            transcripts,
            events: events.clone(),
            live: live.clone(),
            link_origin: link_sharing.origin(),
            server_address,
            internet: Arc::new(internet.clone()),
            takeout: imports.clone(),
            packs,
        },
        &Stopping::new(stopped.clone()),
        &mut background,
    )
    .await?;
    // After the modules, so an import a restart stopped finds the modules
    // that store its products.
    background.spawn(imports.clone().run(until_stopped()));

    if settings.is_none() && has_owner {
        serve_http(
            AppState {
                identity,
                setup: None,
                health,
                admin_access: admin_access()?,
                modules,
                backup: Some(backup),
                storage: Some(storage),
                updates: Some(updates),
                switches: Some(switches),
                web: web.clone(),
                events: Some(events),
                live: Some(live),
                remote: Some(remote),
                link_sharing: Some(link_sharing),
                thumbnails: Some(thumbnails.clone()),
                takeout: Some(imports),
                server_name: Some(server_names),
                time_zones: Some(time_zones),
                texts: Some(texts.clone()),
            },
            until_stopped,
        )
        .await?;
        finish(background).await?;
        tracing::info!("stopped");
        return Ok(Served::Stopped);
    }

    let https = listen("ACCORDION_HTTPS_LISTEN", 443).await?;
    let http = listen("ACCORDION_HTTP_LISTEN", 80).await?;
    let http_port = http.local_addr()?.port();
    notify_ready();
    let https_port = https.local_addr()?.port();
    let address = address_source()?;
    let setup = if has_owner {
        None
    } else {
        Some(Setup::start(SetupOptions {
            data_dir: data_dir.clone(),
            gateway_dir: gateway_dir.clone(),
            authority: certificate_authority()?,
            https_port,
            open_window: setup_window()?,
            address,
            backup: Some(backup.clone()),
            server_names: server_names.clone(),
            time_zones: time_zones.clone(),
        })?)
    };
    let local_name_on = local_name_on()?;
    let mut state = AppState {
        identity,
        setup: setup.as_ref().map(|(setup, _)| Arc::clone(setup)),
        health,
        admin_access: admin_access()?,
        modules,
        backup: Some(backup),
        storage: Some(storage),
        updates: Some(updates),
        switches: Some(switches),
        web: web.clone(),
        events: Some(events),
        live: Some(live),
        remote: Some(remote),
        link_sharing: Some(link_sharing),
        thumbnails: Some(thumbnails),
        takeout: Some(imports),
        server_name: Some(server_names.clone()),
        time_zones: Some(time_zones),
        texts: Some(texts),
    };

    let local_name = if local_name_on {
        announce_local_name(
            &mut state.health,
            http.local_addr()?.port(),
            until_stopped(),
        )
    } else {
        None
    };

    // Port 80 serves the wizard until the server has a name, then the
    // redirect to HTTPS. After setup in this run, the wizard keeps serving it
    // and sends everyone to HTTPS itself.
    let (settings, port_80) = match (settings, setup) {
        (Some(settings), setup) => {
            if let Some((setup, _)) = setup {
                let origin = setup::https_origin(&settings.name, https_port);
                setup.set_origin(origin.clone());
                tracing::info!(
                    "Accordion has a name but no owner yet. Open {origin}/setup to create the \
                     owner account. The setup code is {}.",
                    setup.display_code()
                );
            }
            let redirect = tls::serve_plain(
                http,
                redirect_to_https(settings.name.clone(), https_port),
                until_stopped(),
            );
            (settings, tokio::spawn(redirect))
        }
        (None, Some((setup, mut named))) => {
            log_wizard(&setup, http.local_addr()?.port());
            let mut restored = setup.restored();
            let wizard = tokio::spawn(tls::serve_plain(
                http,
                setup::wizard_router(setup),
                until_stopped(),
            ));
            let named = async { named.wait_for(Option::is_some).await.ok()?.clone() };
            let restored = async { restored.wait_for(|&restored| restored).await.is_ok() };
            let served = tokio::select! {
                Some(settings) = named => Err(settings),
                true = restored => Ok(Served::Restored),
                () = until_stopped() => Ok(Served::Stopped),
            };
            match served {
                Err(settings) => (settings, wizard),
                Ok(served) => {
                    let _ = stop.send(true);
                    wizard.await?;
                    if let Some(local_name) = local_name {
                        local_name.await?;
                    }
                    finish(background).await?;
                    tracing::info!("stopped");
                    return Ok(served);
                }
            }
        }
        (None, None) => unreachable!("a server without a name or owner runs the wizard"),
    };
    address_known.send_replace(Some(settings.name.to_string()));

    serve_https(
        state,
        &gateway_dir,
        settings,
        address,
        (https, http_port),
        until_stopped,
    )
    .await?;
    port_80.await?;
    if let Some(local_name) = local_name {
        local_name.await?;
    }
    finish(background).await?;
    tracing::info!("stopped");
    Ok(Served::Stopped)
}

/// Starts Accordion again in place of this process, after the setup wizard
/// restored a backup. Nothing from this run stays open, such as a database
/// connection that could write to the restored database's files. Returns only
/// if it couldn't.
fn start_again() -> Box<dyn Error> {
    use std::os::unix::process::CommandExt;

    tracing::info!("starting again to open the restored backup");
    let err = match std::env::current_exe() {
        Ok(program) => std::process::Command::new(program)
            .args(std::env::args_os().skip(1))
            .exec(),
        Err(err) => err,
    };
    format!(
        "Accordion restored the backup, but couldn't start again ({err}). Start Accordion \
         again to finish."
    )
    .into()
}

/// Waits for background work, such as storage upkeep, to finish after the
/// server stops.
async fn finish(mut background: JoinSet<()>) -> Result<(), Box<dyn Error>> {
    while let Some(result) = background.join_next().await {
        result?;
    }
    Ok(())
}

/// Starts announcing `accordion.local`, and returns the task that keeps it
/// going until `stopped` completes.
fn announce_local_name(
    health: &mut Health,
    http_port: u16,
    stopped: impl Future<Output = ()> + Send + 'static,
) -> Option<tokio::task::JoinHandle<()>> {
    match LocalName::announce(http_port) {
        Ok(local_name) => {
            health.local_name = Some(local_name.status());
            Some(tokio::spawn(local_name.run(stopped)))
        }
        Err(err) => {
            tracing::warn!(
                "Accordion couldn't announce {LOCAL_NAME} on the network ({err}). Devices can \
                 still reach the server by its address."
            );
            let (_, status) = watch::channel(LocalNameStatus::Failed {
                error: err.to_string(),
            });
            health.local_name = Some(status);
            None
        }
    }
}

/// Logs where to find the wizard. Without a screen, the log is where the
/// admin finds the setup code.
fn log_wizard(setup: &Setup, port: u16) {
    let port = if port == 80 {
        String::new()
    } else {
        format!(":{port}")
    };
    // A server can be on more than one network, such as a Raspberry Pi
    // that's also a Wi-Fi access point, so offer its address on each.
    let addresses: Vec<String> = std::iter::once(format!("http://accordion.local{port}"))
        .chain(
            accordion_gateway::address::network_addresses()
                .into_iter()
                .map(|address| format!("http://{address}{port}")),
        )
        .collect();
    let window = if setup.window_open() {
        " For the next 30 minutes, the wizard doesn't need the code."
    } else {
        ""
    };
    tracing::info!(
        "Accordion isn't set up yet. On a device on the same network, open {}, and enter \
         the setup code {}.{window}",
        or_list(&addresses),
        setup.display_code()
    );
}

/// "a", "a or b", or "a, b, or c".
fn or_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} or {second}"),
        [rest @ .., last] => format!("{}, or {last}", rest.join(", ")),
    }
}

/// Serves plain HTTP, for development when there's an owner but no name.
/// Remote access's tunnel serves the same routes, for testing it.
async fn serve_http<F, S>(state: AppState, until_stopped: F) -> Result<(), Box<dyn Error>>
where
    F: Fn() -> S,
    S: Future<Output = ()> + Send + 'static,
{
    let listen = std::env::var("ACCORDION_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = bind(&listen, "ACCORDION_LISTEN").await?;
    notify_ready();
    tracing::info!(
        "no server name is set, so serving plain HTTP on http://{}",
        listener.local_addr()?
    );

    let port = listener.local_addr()?.port();
    let (tunnel, remote_work) = match &state.remote {
        Some(remote) => {
            let (connections, work) = remote.start(
                RemoteSite::Unnamed,
                address_source()?,
                &[port],
                &until_stopped,
            );
            (connections.into_iter().next(), Some(work))
        }
        None => (None, None),
    };
    let links_work = match (&state.link_sharing, state.modules.links()) {
        (Some(sharing), Some(pages)) => Some(sharing.start(
            LinkSite::Unnamed,
            address_source()?,
            links_listen(Some(listener.local_addr()?.ip()))?,
            pages,
            &until_stopped,
        )),
        _ => None,
    };
    let links_work = async {
        if let Some(work) = links_work {
            work.await;
        }
    };
    let app = router(state, &Site::Unnamed);
    let tunnel_server = async {
        if let Some(tunnel) = tunnel {
            tls::serve_tunnel(tunnel, None, app.clone(), until_stopped()).await;
        }
    };
    let remote_work = async {
        if let Some(work) = remote_work {
            work.await;
        }
    };
    // The gateway's listener, as for HTTPS, so stopping doesn't wait on a
    // connection whose other end is gone.
    tokio::join!(
        tls::serve_plain(listener, app.clone(), until_stopped()),
        tunnel_server,
        remote_work,
        links_work,
    );
    Ok(())
}

/// Serves HTTPS for the server's name, and keeps the certificate and the
/// name's address record current. Remote access's tunnel serves the same
/// routes, and the redirect to HTTPS on `http_port`.
async fn serve_https<F, S>(
    mut state: AppState,
    gateway_dir: &Path,
    settings: Settings,
    address: Option<AddressSource>,
    (https, http_port): (TcpListener, u16),
    until_stopped: F,
) -> Result<(), Box<dyn Error>>
where
    F: Fn() -> S,
    S: Future<Output = ()>,
{
    let https_port = https.local_addr()?.port();
    let site = Site::named(settings.name.clone(), https_port);
    let certs = CertStore::new();
    let renewer = Renewer::from_settings(gateway_dir, &settings, certs.clone())?;
    let publisher = match address {
        Some(source) => {
            let publisher = AddressPublisher::from_settings(&settings, source)?;
            Some(match &state.switches {
                Some(switches) => publisher.with_switch(switches.address()),
                None => publisher,
            })
        }
        None => None,
    };
    state.health.name = Some(NameHealth {
        name: settings.name.clone(),
        authority: settings.authority,
        provider: settings.provider,
        certificate: renewer.status(),
        address: publisher.as_ref().map(AddressPublisher::status),
    });
    tracing::info!(
        "serving https://{} on {}",
        settings.name,
        https.local_addr()?
    );

    let publish = async {
        if let Some(publisher) = publisher {
            publisher.run(until_stopped()).await;
        }
    };
    let remote = state.remote.clone();
    let (tunnel, remote_work) = match &remote {
        Some(remote) => {
            let dns = Provider::new(settings.provider, settings.token.clone())
                .map_err(|err| format!("Accordion couldn't set up the DNS provider: {err}"))?;
            let (connections, work) = remote.start(
                RemoteSite::Named {
                    name: settings.name.clone(),
                    dns: Box::new(dns),
                },
                address,
                &[https_port, http_port],
                &until_stopped,
            );
            (Some(connections), Some(work))
        }
        None => (None, None),
    };
    let links_work = match (&state.link_sharing, state.modules.links()) {
        (Some(sharing), Some(pages)) => Some(sharing.start(
            LinkSite::Named {
                settings: Box::new(settings.clone()),
                gateway_dir: gateway_dir.to_owned(),
            },
            address,
            links_listen(None)?,
            pages,
            &until_stopped,
        )),
        _ => None,
    };
    let links_work = async {
        if let Some(work) = links_work {
            work.await;
        }
    };
    let tls_config = tls::server_config(certs.clone());
    let internet = match &state.health.internet {
        Some(internet) => Some(internet.start(
            &settings,
            gateway_dir.to_owned(),
            certs,
            tls_config.clone(),
            mail_listen()?,
            accordion_server::internet::AppPorts {
                imap: app_listen("ACCORDION_IMAP_LISTEN", 993)?,
                smtps: app_listen("ACCORDION_SMTPS_LISTEN", 465)?,
                submission: app_listen("ACCORDION_SUBMISSION_LISTEN", 587)?,
            },
            until_stopped(),
        )?),
        None => None,
    };
    let internet_work = async {
        if let Some(work) = internet {
            work.await;
        }
    };
    let app = router(state, &site);
    let tunnel_servers = async {
        if let Some([https, http]) = tunnel.and_then(|tunnel| <[_; 2]>::try_from(tunnel).ok()) {
            tokio::join!(
                tls::serve_tunnel(
                    https,
                    Some(tls_config.clone()),
                    app.clone(),
                    until_stopped()
                ),
                tls::serve_tunnel(
                    http,
                    None,
                    redirect_to_https(settings.name.clone(), https_port),
                    until_stopped(),
                ),
            );
        }
    };
    let remote_work = async {
        if let Some(work) = remote_work {
            work.await;
        }
    };
    tokio::join!(
        tls::serve(https, tls_config.clone(), app.clone(), until_stopped()),
        renewer.run(until_stopped()),
        publish,
        tunnel_servers,
        remote_work,
        links_work,
        internet_work,
    );
    Ok(())
}

/// Shows the setup code, for a server whose log is hard to reach.
fn show_setup_code() -> Result<(), Box<dyn Error>> {
    let path = data_dir()?.join(SETUP_CODE_FILE);
    let code = setup::read_code(&path)
        .map_err(|err| format!("Accordion couldn't read {}: {err}", path.display()))?;
    match code {
        Some(code) => {
            println!("{}", setup::group_code(&code));
            Ok(())
        }
        None => {
            Err("There's no setup code. Accordion is already set up, or hasn't started yet.".into())
        }
    }
}

/// Creates the owner account from the command line.
///
/// This stands in for the setup wizard until it exists. The password is read
/// from standard input, so it can be piped in rather than typed, because
/// typing shows it on screen.
async fn create_owner(username: &str, display_name: &str) -> Result<(), Box<dyn Error>> {
    let identity = start_identity(&data_dir()?).await?;
    let password = read_line(&format!("Password for {username}: "))?;

    let user = identity
        .create_user(NewUser {
            username: username.to_owned(),
            display_name: display_name.to_owned(),
            role: Role::Owner,
            password,
        })
        .await?;
    eprintln!("Created the owner account {}.", user.username);
    // The wizard's code isn't needed once there's an owner.
    let _ = std::fs::remove_file(data_dir()?.join(SETUP_CODE_FILE));
    Ok(())
}

/// Makes a link for the owner to choose a new password, for when they've
/// forgotten it.
///
/// Nobody can reset the owner's password on `/people`, so an admin can't take
/// over the server. This command needs access to the server itself, which can
/// already read everything, so it gives no one new power. It prints a link to
/// `/welcome` rather than asking for the password here, so the password isn't
/// shown on screen and a password manager can save it.
async fn reset_owner_password() -> Result<(), Box<dyn Error>> {
    let data_dir = data_dir()?;
    let identity = start_identity(&data_dir).await?;
    let owner = identity
        .members()
        .await?
        .into_iter()
        .map(|member| member.user)
        .find(|user| user.role == Role::Owner)
        .ok_or(
            "This server has no owner yet, so there's no password to reset. Open the setup wizard \
             to create the owner account.",
        )?;
    let origin = match Settings::load(&gateway_dir(&data_dir))? {
        Some(settings) => {
            setup::https_origin(&settings.name, listen_port("ACCORDION_HTTPS_LISTEN", 443))
        }
        None => plain_http_origin(),
    };
    // They forgot it, so their devices stay connected. If someone else might
    // know it, they can delete app passwords once they're signed in.
    let (token, _) = identity
        .make_password_link(owner.id, AppPasswords::Keep)
        .await?;
    eprintln!(
        "Your password for {} is reset, and you're signed out everywhere. Devices that use app \
         passwords stay connected.\n\nTo choose a new password, open this link in a browser. It \
         works once, in the next 24 hours:\n",
        owner.username
    );
    println!("{origin}/welcome#{}", token.as_str());
    eprintln!(
        "\nIf someone else might know the old password, delete your app passwords on your account \
         page after you sign in."
    );
    Ok(())
}

/// The port in an address setting such as `ACCORDION_HTTPS_LISTEN`.
fn listen_port(variable: &str, default: u16) -> u16 {
    std::env::var(variable)
        .ok()
        .and_then(|address| address.parse::<SocketAddr>().ok())
        .map_or(default, |address| address.port())
}

/// Where a server with no name serves plain HTTP. An address that means
/// every interface, such as `0.0.0.0`, isn't one a browser can open, so it
/// becomes `localhost`.
fn plain_http_origin() -> String {
    let listen = std::env::var("ACCORDION_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    match listen.parse::<SocketAddr>() {
        Ok(address) if address.ip().is_unspecified() => {
            format!("http://localhost:{}", address.port())
        }
        _ => format!("http://{listen}"),
    }
}

/// Sets the server's name and DNS provider, and gets its first certificate.
///
/// This stands in for the setup wizard's name step until it exists. The API
/// token is read from standard input, like the owner's password. The settings
/// are saved only after a certificate arrives, so a mistyped token isn't kept.
async fn set_name(name: &str, provider: &str, authority: Authority) -> Result<(), Box<dyn Error>> {
    let name: ServerName = name.parse()?;
    let provider: ProviderKind = provider.parse()?;
    let gateway_dir = gateway_dir(&data_dir()?);
    if let Some(current) = Settings::load(&gateway_dir)?
        && current.name != name
    {
        eprintln!("This replaces the server's current name, {}.", current.name);
    }

    eprintln!(
        "Accordion gets its certificate from Let's Encrypt. Continuing means agreeing to the Let's \
         Encrypt Subscriber Agreement: https://letsencrypt.org/repository/"
    );
    let token = read_line(&format!("{provider} API token: "))?;
    let token = token.trim().to_owned();
    if token.is_empty() {
        return Err(format!(
            "Accordion needs an API token from {provider}. Create one, then run this command again."
        )
        .into());
    }

    let settings = Settings {
        name,
        provider,
        token,
        authority,
    };
    let renewer = Renewer::from_settings(&gateway_dir, &settings, CertStore::new())?;
    eprintln!(
        "Getting a certificate for {}. This can take a few minutes while the DNS change reaches \
         {provider}'s nameservers.",
        settings.name
    );
    renewer.renew().await?;
    settings.save(&gateway_dir)?;
    eprintln!(
        "Got a certificate for {name}. Start Accordion, or restart it if it's running, to serve \
         https://{name}.",
        name = settings.name
    );
    Ok(())
}

/// Shows `prompt` and reads one line from standard input.
fn read_line(prompt: &str) -> io::Result<String> {
    eprint!("{prompt}");
    io::stderr().flush()?;
    let mut line = String::new();
    let stdin = io::stdin();
    stdin.lock().read_line(&mut line)?;
    // Piped input isn't echoed, so end the prompt's line here instead.
    if !stdin.is_terminal() {
        eprintln!();
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn data_dir() -> Result<PathBuf, Box<dyn Error>> {
    let data_dir =
        PathBuf::from(std::env::var_os("ACCORDION_DATA_DIR").unwrap_or_else(|| "data".into()));
    std::fs::create_dir_all(&data_dir).map_err(|err| {
        format!(
            "Accordion couldn't create its data folder {}: {err}",
            data_dir.display()
        )
    })?;
    Ok(data_dir)
}

/// The worker service from `ACCORDION_WORKERS`, if it's set, with `jobs/`
/// in the data folder ready for its jobs.
fn workers(data_dir: &Path) -> Result<Option<accordion_sandbox::Workers>, Box<dyn Error>> {
    let Some(socket) = std::env::var_os("ACCORDION_WORKERS").filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    let jobs = data_dir.join("jobs");
    // Folders left from before a restart. A job's user may have left files
    // the server can't remove, which only cost a little space.
    if let Ok(entries) = std::fs::read_dir(&jobs) {
        for entry in entries.flatten() {
            if let Err(err) = std::fs::remove_dir_all(entry.path()) {
                tracing::warn!("couldn't remove {}: {err}", entry.path().display());
            }
        }
    }
    std::fs::create_dir_all(&jobs)?;
    // Jobs' users pass through it to their own folders, without listing it.
    std::fs::set_permissions(&jobs, std::os::unix::fs::PermissionsExt::from_mode(0o711))?;
    tracing::info!(
        "workers run through the worker service at {}",
        Path::new(&socket).display()
    );
    Ok(Some(accordion_sandbox::Workers {
        socket: socket.into(),
        jobs,
    }))
}

/// Runs the worker service until it fails.
fn run_workers() -> ExitCode {
    use accordion_sandbox::service::{self, Config, JOB_UIDS};
    let run = || -> Result<(), Box<dyn Error>> {
        let data_dir = data_dir()?;
        let listener = match service::from_systemd() {
            Some(listener) => listener,
            None => {
                let socket = std::env::var_os("ACCORDION_WORKERS")
                    .filter(|path| !path.is_empty())
                    .ok_or("Set ACCORDION_WORKERS to the socket the worker service listens on.")?;
                service::listen(Path::new(&socket))?
            }
        };
        let launcher = std::env::current_exe()?;
        service::serve(Config {
            listener,
            jobs: data_dir.join("jobs"),
            uids: Some(JOB_UIDS),
            programs: vec![PathBuf::from("/usr"), launcher.clone()],
            launcher,
        })?;
        Ok(())
    };
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("The worker service stopped: {err}");
            ExitCode::FAILURE
        }
    }
}

/// The gateway keeps the server's name, DNS token, and certificate here.
fn gateway_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("gateway")
}

/// Opens the database. Where umbrelOS installs updates, a new version's
/// first start copies it first, since umbrelOS can't roll an update back.
async fn open_database(data_dir: &Path) -> Result<Database, Box<dyn Error>> {
    let path = data_dir.join("accordion.db");
    let existed = path.exists();
    let db = Database::open(&path)?;
    if UpdatedBy::from_env()? == UpdatedBy::Umbrel {
        let version = env!("CARGO_PKG_VERSION");
        let made = before_update::copy_database(&db, data_dir, existed, version)
            .await
            .map_err(|err| {
                format!(
                    "Accordion couldn't copy its database before starting version {version}: \
                     {err}. Check that the drive has space for another copy of {}, then start \
                     Accordion again.",
                    path.display()
                )
            })?;
        if let Some(copy) = made {
            tracing::info!(copy = %copy.display(), "copied the database before starting {version}");
        }
    }
    Ok(db)
}

async fn start_identity(data_dir: &Path) -> Result<Identity, Box<dyn Error>> {
    Ok(Identity::new(open_database(data_dir).await?).await?)
}

/// Whether the wizard skips the setup code for its first 30 minutes.
/// Where restic is: `ACCORDION_RESTIC`, or next to this program, where
/// packages install it, or on `PATH`.
fn restic_program() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("ACCORDION_RESTIC").filter(|path| !path.is_empty()) {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err(format!(
                "ACCORDION_RESTIC is \"{}\". Set it to restic's full path, starting with /.",
                path.display()
            ));
        }
        return Ok(path);
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("restic")));
    let on_path = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|dir| dir.join("restic"));
    match beside
        .into_iter()
        .chain(on_path)
        .find(|path| path.is_file())
    {
        Some(path) => Ok(path),
        None => {
            // The server still starts, and the backups page and health page
            // say what's wrong once a backup tries to run.
            tracing::warn!(
                "Accordion couldn't find restic, so backups won't work. Install restic, or \
                 set ACCORDION_RESTIC to its full path."
            );
            Ok(PathBuf::from("restic"))
        }
    }
}

fn setup_window() -> Result<bool, String> {
    match std::env::var("ACCORDION_SETUP_WINDOW")
        .as_deref()
        .map(str::trim)
    {
        Err(_) | Ok("off") => Ok(false),
        Ok("on") => Ok(true),
        Ok(other) => Err(format!(
            "ACCORDION_SETUP_WINDOW is \"{other}\". Set it to on or off."
        )),
    }
}

fn certificate_authority() -> Result<Authority, String> {
    match std::env::var("ACCORDION_CERTIFICATE_AUTHORITY")
        .as_deref()
        .map(str::trim)
    {
        Err(_) | Ok("lets-encrypt") => Ok(Authority::LetsEncrypt),
        Ok("lets-encrypt-staging") => Ok(Authority::LetsEncryptStaging),
        Ok(other) => Err(format!(
            "ACCORDION_CERTIFICATE_AUTHORITY is \"{other}\". Set it to lets-encrypt, or to \
             lets-encrypt-staging for test certificates that browsers don't trust."
        )),
    }
}

fn admin_access() -> Result<AdminAccess, String> {
    match std::env::var("ACCORDION_ADMIN_ACCESS")
        .as_deref()
        .map(str::trim)
    {
        Err(_) | Ok("home-network") => Ok(AdminAccess::HomeNetwork),
        Ok("anywhere") => Ok(AdminAccess::Anywhere),
        Ok(other) => Err(format!(
            "ACCORDION_ADMIN_ACCESS is \"{other}\". Set it to home-network, or to anywhere \
             for a server with no home network."
        )),
    }
}

/// Whether to announce `accordion.local`.
fn local_name_on() -> Result<bool, String> {
    match std::env::var("ACCORDION_LOCAL_NAME")
        .as_deref()
        .map(str::trim)
    {
        Err(_) | Ok("on") => Ok(true),
        Ok("off") => Ok(false),
        Ok(other) => Err(format!(
            "ACCORDION_LOCAL_NAME is \"{other}\". Set it to on or off."
        )),
    }
}

/// Where the address for the name's DNS record comes from, or `None` to
/// leave the record alone.
fn address_source() -> Result<Option<AddressSource>, String> {
    let Ok(value) = std::env::var("ACCORDION_ADDRESS") else {
        if in_container() {
            tracing::warn!(
                "Accordion is running in a container, where it can't see the machine's network \
                 address, so it won't update the name's DNS record. Set ACCORDION_ADDRESS to the \
                 machine's address on the home network, or point the name at it yourself."
            );
            return Ok(None);
        }
        return Ok(Some(AddressSource::Detect));
    };
    match value.trim() {
        "auto" => Ok(Some(AddressSource::Detect)),
        "off" => Ok(None),
        other => other
            .parse::<IpAddr>()
            .map(|address| Some(AddressSource::Fixed(address)))
            .map_err(|_| {
                format!(
                    "ACCORDION_ADDRESS is \"{other}\", which isn't an address. Set it to auto, \
                     off, or the server's address on the home network, such as 192.168.1.20."
                )
            }),
    }
}

/// Where link sharing's listener listens (decision 22): the setting, or
/// port 8443 at every address, or at `unnamed`'s address on a server
/// without a name, which serves plain HTTP only where its own does.
fn links_listen(unnamed: Option<IpAddr>) -> Result<SocketAddr, String> {
    if let Ok(value) = std::env::var("ACCORDION_LINKS_LISTEN") {
        return value.trim().parse().map_err(|_| {
            format!(
                "ACCORDION_LINKS_LISTEN is \"{value}\", which isn't an address and port. Set it \
                 to one, such as [::]:8443."
            )
        });
    }
    let ip = unnamed.unwrap_or(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED));
    Ok(SocketAddr::new(ip, link_sharing::DEFAULT_LISTEN_PORT))
}

/// Where mail from other servers comes in: port 25 at every address, or
/// what `ACCORDION_MAIL_LISTEN` says, for trying Mail without root.
fn mail_listen() -> Result<SocketAddr, String> {
    if let Ok(value) = std::env::var("ACCORDION_MAIL_LISTEN") {
        return value.trim().parse().map_err(|_| {
            format!(
                "ACCORDION_MAIL_LISTEN is \"{value}\", which isn't an address and port. Set it \
                 to one, such as [::]:2525."
            )
        });
    }
    Ok(SocketAddr::new(
        IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
        25,
    ))
}

/// Where mail apps connect for one service: `port` at every address, or
/// what `variable` says, for trying mail apps without root:
/// `ACCORDION_IMAP_LISTEN` (993), `ACCORDION_SMTPS_LISTEN` (465), and
/// `ACCORDION_SUBMISSION_LISTEN` (587).
fn app_listen(variable: &str, port: u16) -> Result<SocketAddr, String> {
    if let Ok(value) = std::env::var(variable) {
        return value.trim().parse().map_err(|_| {
            format!(
                "{variable} is \"{value}\", which isn't an address and port. Set it to one, \
                 such as [::]:{}.",
                u32::from(port) + 9000
            )
        });
    }
    Ok(SocketAddr::new(
        IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
        port,
    ))
}

/// The UDP port remote access offers until an admin chooses one.
fn remote_port() -> Result<u16, String> {
    let Ok(value) = std::env::var("ACCORDION_REMOTE_PORT") else {
        return Ok(accordion_gateway::tunnel::DEFAULT_PORT);
    };
    match value.trim().parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(format!(
            "ACCORDION_REMOTE_PORT is \"{value}\", which isn't a port. Set it to a number from \
             1 to 65535, such as 51822."
        )),
    }
}

/// Docker and Podman each leave a file at the root of the container.
fn in_container() -> bool {
    Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()
}

/// Listens on the address in `variable`, or on `port` at every address.
async fn listen(variable: &str, port: u16) -> Result<TcpListener, String> {
    if let Ok(address) = std::env::var(variable) {
        return bind(&address, variable).await;
    }
    // On Linux, listening on [::] accepts IPv4 connections too. It fails
    // where IPv6 is turned off, so fall back to IPv4 alone.
    match TcpListener::bind(("::", port)).await {
        Ok(listener) => Ok(listener),
        Err(_) => bind(&format!("0.0.0.0:{port}"), variable).await,
    }
}

async fn bind(address: &str, variable: &str) -> Result<TcpListener, String> {
    TcpListener::bind(address).await.map_err(|err| {
        let next = match err.kind() {
            io::ErrorKind::PermissionDenied => format!(
                " Ports below 1024 need the CAP_NET_BIND_SERVICE capability. Grant it to \
                 Accordion, or set {variable} to a higher port."
            ),
            io::ErrorKind::AddrInUse => format!(
                " Another program is using that port. Stop it, or set {variable} to another \
                 address."
            ),
            _ => String::new(),
        };
        format!("Accordion couldn't listen on {address}: {err}.{next}")
    })
}

/// Tells systemd the server is ready: its database is up to date and it's
/// listening. The update helper waits for this before it trusts a new
/// version (decision 12). Outside systemd, there's no one to tell.
fn notify_ready() {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};

    let Some(path) = std::env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let path = path.to_string_lossy().into_owned();
    // A name that starts with @ is in the abstract namespace, not a file.
    let address = match path.strip_prefix('@') {
        Some(name) => SocketAddr::from_abstract_name(name.as_bytes()),
        None => SocketAddr::from_pathname(&path),
    };
    let sent =
        address.and_then(|address| UnixDatagram::unbound()?.send_to_addr(b"READY=1", &address));
    if let Err(err) = sent {
        tracing::warn!(%err, "couldn't tell systemd that Accordion is ready");
    }
}

/// Waits for Ctrl+C, or for SIGTERM from systemd or Docker.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("couldn't listen for Ctrl+C");
    };
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("couldn't listen for SIGTERM")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_addresses_with_a_serial_comma() {
        let items = |list: &[&str]| list.iter().map(|item| item.to_string()).collect::<Vec<_>>();
        assert_eq!(or_list(&items(&["a"])), "a");
        assert_eq!(or_list(&items(&["a", "b"])), "a or b");
        assert_eq!(or_list(&items(&["a", "b", "c"])), "a, b, or c");
    }
}
