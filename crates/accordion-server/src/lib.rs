//! The Accordion server: one process that serves every module, built on the
//! core services in `accordion-core` (decision 1 in `docs/decisions`).

mod account;
mod autoconfig;
mod backups;
pub mod connections;
mod device;
mod device_setups;
mod directory;
mod groups;
pub mod health;
mod home;
pub mod internet;
pub mod link_sharing;
mod live;
mod log;
pub mod modules;
pub mod network;
mod oauth;
pub mod ocr;
mod origin;
pub mod packs;
mod people;
mod pictures;
mod previews;
pub mod remote;
mod requests;
mod retention;
pub mod server_name;
mod session;
pub mod setup;
mod signing;
mod takeout;
pub mod time_zone;
pub mod transcripts;
pub mod updates;
pub mod web;
mod web_fetch;
mod welcome;

use std::sync::Arc;

use accordion_core::backup::Backup;
use accordion_core::events::Events;
use accordion_core::identity::Identity;
use accordion_core::live::Live;
use accordion_core::storage::Storage;
use accordion_gateway::host::reject_unknown_hosts;
use accordion_gateway::{AllowedHosts, ServerName};
use axum::Router;
use axum::extract::FromRef;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::{get, post};

/// Shared state for every request handler. Cloning it is cheap.
#[derive(Clone)]
pub struct AppState {
    pub identity: Identity,
    /// The setup wizard, until the server has an owner.
    pub setup: Option<Arc<setup::Setup>>,
    /// What the health page reports.
    pub health: health::Health,
    /// Who can open the setup and admin pages.
    pub admin_access: network::AdminAccess,
    /// The modules, such as Drive and Notes, and which are running.
    pub modules: modules::Modules,
    /// Backups, once the server is running with an owner.
    pub backup: Option<Backup>,
    /// Everyone's files, for the People page when it deletes an account.
    pub storage: Option<Storage>,
    /// Checks for newer releases, once the server is running.
    pub updates: Option<updates::Updates>,
    /// The Network page's switches, once the server is running.
    pub switches: Option<connections::Switches>,
    /// The web app's files (decision 13), if this server has them.
    pub web: Option<web::WebApp>,
    /// The event log, for the activity logs in Settings, once the server is
    /// running.
    pub events: Option<Events>,
    /// Live updates (decision 19), once the server is running.
    pub live: Option<Live>,
    /// Remote access (decision 21), once the server is running.
    pub remote: Option<remote::RemoteAccess>,
    /// Link sharing (decision 22), once the server is running.
    pub link_sharing: Option<link_sharing::LinkSharing>,
    /// Thumbnails and previews, for their settings, once the server is
    /// running.
    pub thumbnails: Option<accordion_core::thumbnails::Thumbnails>,
    /// Imports from Google Takeout (decision 34), once the server is
    /// running.
    pub takeout: Option<accordion_core::takeout::Imports>,
    /// The server's name, such as "Riverside" (decision 39), once the
    /// server is running.
    pub server_name: Option<server_name::ServerNames>,
    /// The server's time zone, which schedules such as nightly backups run
    /// in, once the server is running.
    pub time_zones: Option<accordion_core::time_zone::TimeZones>,
    /// Search's text reading, for the OCR setting (decision 42), once the
    /// server is running.
    pub texts: Option<accordion_core::texts::Texts>,
}

/// Lets the sign-in checks from `accordion-module` find identity.
impl FromRef<AppState> for Identity {
    fn from_ref(state: &AppState) -> Self {
        state.identity.clone()
    }
}

/// How clients reach the server.
#[derive(Clone, Debug)]
pub enum Site {
    /// No name is set yet, so the server serves plain HTTP for development
    /// and compares `Origin` with the `Host` header.
    Unnamed,
    /// The server answers only to `name`, over HTTPS at `origin`.
    Named { name: ServerName, origin: String },
}

impl Site {
    /// The site for `name`, served on HTTPS `port`.
    pub fn named(name: ServerName, port: u16) -> Self {
        let origin = if port == 443 {
            format!("https://{name}")
        } else {
            format!("https://{name}:{port}")
        };
        Self::Named { name, origin }
    }
}

/// Builds the server's routes. They're built again each time a module is
/// turned on or off, so requests reach only the modules that are running.
pub fn router(state: AppState, site: &Site) -> Router {
    let site = site.clone();
    modules::swapping(state.modules.changes(), move |mounted| {
        routes(state.clone(), &site, mounted)
    })
}

/// The server's routes, with the modules in `mounted`.
fn routes(state: AppState, site: &Site, mounted: &modules::Mounted) -> Router {
    let expected_origin = match site {
        Site::Unnamed => None,
        Site::Named { origin, .. } => Some(Arc::<str>::from(origin.as_str())),
    };
    let web_app_pages = mounted.in_web_app();
    let internet = state.health.internet.clone();
    let remote_access = state.remote.clone();
    // Module routes sit inside the same host and cross-site checks as the
    // server's own (decision 7).
    let router = mounted
        .mount(Router::new())
        .route(
            "/api/session",
            get(session::current)
                .post(session::sign_in)
                .delete(session::sign_out),
        )
        .route("/api/session/confirm", post(session::confirm))
        .merge(home::routes())
        .merge(account::routes())
        .merge(oauth::routes())
        .merge(log::account_routes())
        .merge(live::routes())
        .merge(remote::routes())
        .merge(device_setups::routes())
        .merge(directory::routes())
        .merge(groups::routes())
        .merge(pictures::routes())
        .merge(welcome::routes())
        .merge(server_name::routes())
        .merge(updates::app_routes())
        .merge(takeout::routes())
        .merge(web::routes(web_app_pages.into_iter()))
        .merge(
            setup::owner_routes()
                .merge(health::routes())
                .merge(backups::routes())
                .merge(people::routes())
                .merge(pictures::admin_routes())
                .merge(groups::admin_routes())
                .merge(updates::routes())
                .merge(connections::routes())
                .merge(remote::admin_routes())
                .merge(device_setups::admin_routes())
                .merge(link_sharing::admin_routes())
                .merge(log::admin_routes())
                .merge(retention::admin_routes())
                .merge(previews::admin_routes())
                .merge(modules::admin_routes())
                .merge(server_name::admin_routes())
                .merge(time_zone::admin_routes())
                .merge(ocr::admin_routes())
                .route_layer(from_fn_with_state(
                    state.admin_access,
                    network::only_home_network,
                )),
        )
        .layer(from_fn_with_state(
            expected_origin,
            origin::reject_cross_origin,
        ))
        .with_state(state);
    // Outside the checks below, so a code's temporary tunnel key reaches
    // nothing but the address that redeems the code (decision 23).
    let router = router.layer(from_fn_with_state(
        remote_access,
        remote::limit_temporary_keys,
    ));
    let router = match site {
        Site::Unnamed => router,
        // Outside every other check, so requests for other names never reach
        // a handler. That blocks DNS rebinding (decision 5).
        Site::Named { name, .. } => router.layer(from_fn_with_state(
            AllowedHosts::new([name.as_str()]),
            reject_unknown_hosts,
        )),
    };
    // Outside the check of the server's own name, so Thunderbird reaches
    // Mail's autoconfig file under the names Mail points here.
    let router = router.layer(from_fn_with_state(internet, autoconfig::autoconfig));
    router.layer(from_fn(requests::log))
}
