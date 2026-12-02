//! Setting up someone else's computer (decision 25 in `docs/decisions`).
//!
//! On the People page, an admin selects **Set up a computer** next to a
//! person, and sends them the installer link and the setup. The person
//! pastes the setup into Accordion's app, which opens their browser at the
//! sign-in page, or at the welcome page for someone new, through the app's
//! proxy. They sign in as themselves and approve the app.
//!
//! The setup holds no session. On a server with remote access, it carries
//! a temporary tunnel key, which reaches only signing in, the welcome page,
//! and approving an app (`remote::limit_temporary_keys`). Signing in as
//! anyone but the person it's for cancels it. Each person has at most one,
//! good once for 7 days, and the admin and the person can cancel it before
//! it's used.

use accordion_core::identity::{AppPasswords, DeviceSetup, Identity};
use accordion_gateway::tunnel::Key;
use accordion_module::auth::actor;
use accordion_module::{ApiError, Authenticated};
use accordion_types::{DeviceSetupId, UserId};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Serialize;

use crate::AppState;
use crate::account::origin_of;
use crate::people::manageable;
use crate::remote::encode;

/// Where people download Accordion's app for Windows.
pub const INSTALLER: &str = "https://github.com/accordion-suite/accordion-desktop/releases";

/// The People page's routes, which answer only on the home network.
pub fn admin_routes() -> Router<AppState> {
    Router::new()
        .route("/api/people/{id}/device-setup", post(make))
        .route(
            "/api/people/{id}/device-setup/{setup}",
            delete(cancel_for_person),
        )
}

/// Each person's own, for **Apps and devices**.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/account/device-setups", get(mine))
        .route("/api/account/device-setups/{setup}", delete(cancel_mine))
}

/// A setup that's waiting to be used.
#[derive(Serialize)]
pub struct SetupView {
    id: DeviceSetupId,
    created_at: String,
    expires_at: String,
    /// Whether it carries a link to set a first password.
    welcome: bool,
    /// The name of the admin who made it, unless their account is gone.
    made_by: Option<String>,
}

impl SetupView {
    pub async fn new(identity: &Identity, setup: DeviceSetup) -> Result<Self, ApiError> {
        let made_by = match setup.made_by {
            Some(id) => identity.user(id).await?.map(|user| user.display_name),
            None => None,
        };
        Ok(Self {
            id: setup.id,
            created_at: setup.created_at,
            expires_at: setup.expires_at,
            welcome: setup.welcome,
            made_by,
        })
    }
}

#[derive(Serialize)]
struct MadeSetup {
    #[serde(flatten)]
    setup: SetupView,
    /// What the person pastes into the app. Shown once.
    text: String,
    /// The same as a QR code, in SVG.
    qr_code: String,
    /// Where the person downloads the app.
    installer: &'static str,
    /// Whether it works away from the home network, which needs remote
    /// access.
    away: bool,
}

/// `POST /api/people/{id}/device-setup`: makes a setup for the person's
/// computer, replacing any that's waiting. For someone who hasn't set a
/// password yet, it carries a new link to set one, which replaces the link
/// they were sent.
async fn make(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    headers: HeaderMap,
    Path(id): Path<UserId>,
) -> Result<Response, ApiError> {
    manageable(&state, &me, id).await?;
    let has_password = state
        .identity
        .members()
        .await?
        .into_iter()
        .find(|member| member.user.id == id)
        .ok_or_else(ApiError::not_found)?
        .has_password;
    let identity = state.identity.acting_as(actor(&me));
    let welcome = if has_password {
        None
    } else {
        Some(identity.make_password_link(id, AppPasswords::Keep).await?.0)
    };
    let reach = state
        .remote
        .as_ref()
        .and_then(|remote| remote.reachable().ok());
    let key = reach.as_ref().map(|_| Key::generate());
    let made = identity
        .make_device_setup(
            id,
            key.as_ref().map(|key| *key.public().as_bytes()),
            welcome.is_some(),
        )
        .await?;
    let mut text = format!(
        "accordion:add?server={}&setup={}",
        encode(&origin_of(&headers)),
        made.secret.as_str()
    );
    if let Some(welcome) = &welcome {
        text.push_str("&welcome=");
        text.push_str(&encode(welcome.as_str()));
    }
    let away = match (&reach, &key, made.setup.tunnel_host) {
        (Some(reach), Some(key), Some(host)) => {
            text.push_str(&reach.tunnel_fields(key, host));
            true
        }
        _ => false,
    };
    let qr_code = crate::remote::qr_svg(&text).map_err(|err| {
        tracing::error!(%err, "couldn't make a setup's QR code");
        ApiError::server_problem()
    })?;
    tracing::info!(user = %me.user.id, target = %id, away, "made a setup for a computer");
    let setup = SetupView::new(&state.identity, made.setup).await?;
    let mut response = (
        StatusCode::CREATED,
        Json(MadeSetup {
            setup,
            text,
            qr_code,
            installer: INSTALLER,
            away,
        }),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// `DELETE /api/people/{id}/device-setup/{setup}`: cancels a person's setup
/// before it's used.
async fn cancel_for_person(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Path((id, setup)): Path<(UserId, DeviceSetupId)>,
) -> Result<StatusCode, ApiError> {
    manageable(&state, &me, id).await?;
    if !state
        .identity
        .acting_as(actor(&me))
        .cancel_device_setup(id, setup)
        .await?
    {
        return Err(ApiError::not_found());
    }
    tracing::info!(user = %me.user.id, target = %id, "canceled a setup for a computer");
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/account/device-setups`: the setups waiting for the signed-in
/// person's computer.
async fn mine(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
) -> Result<Json<Vec<SetupView>>, ApiError> {
    let mut views = Vec::new();
    for setup in state.identity.device_setups(Some(me.user.id)).await? {
        views.push(SetupView::new(&state.identity, setup).await?);
    }
    Ok(Json(views))
}

/// `DELETE /api/account/device-setups/{setup}`: cancels one, such as one
/// the person didn't expect.
async fn cancel_mine(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Path(setup): Path<DeviceSetupId>,
) -> Result<StatusCode, ApiError> {
    if !state
        .identity
        .acting_as(actor(&me))
        .cancel_device_setup(me.user.id, setup)
        .await?
    {
        return Err(ApiError::not_found());
    }
    tracing::info!(user = %me.user.id, "canceled a setup for their computer");
    Ok(StatusCode::NO_CONTENT)
}
