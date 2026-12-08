//! The server's time zone, which Accordion's schedules run in, such as
//! the hour nightly backups start. The owner chooses it during setup, and
//! admins can change it in Settings.
//!
//! Core keeps it (`accordion_core::time_zone`). It's Accordion's own, so
//! it works without root and inside a container. The computer's time zone
//! is used only until one is chosen.

use accordion_core::events::{Action, NewEvent};
use accordion_core::identity::SignedIn;
use accordion_core::time_zone::{Error, TimeZones};
use accordion_module::{ApiError, Authenticated};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::{AppState, log};

/// For admins on the home network, like the other server settings.
pub fn admin_routes() -> Router<AppState> {
    Router::new().route("/api/server/time-zone", get(time_zone).put(choose))
}

#[derive(Serialize)]
pub(crate) struct TimeZoneView {
    /// The time zone in use, such as `Australia/Perth`.
    name: String,
    /// False while it's the computer's own, since nobody has chosen one.
    chosen: bool,
}

impl From<&TimeZones> for TimeZoneView {
    fn from(time_zones: &TimeZones) -> Self {
        Self {
            name: time_zones.name(),
            chosen: time_zones.chosen().is_some(),
        }
    }
}

/// Chooses a time zone a person asked for, with the error they see when
/// Accordion doesn't know it. Returns the name it replaced.
pub(crate) async fn set(time_zones: &TimeZones, name: &str) -> Result<Option<String>, ApiError> {
    time_zones.set(name).await.map_err(|err| match err {
        Error::Unknown(_) => ApiError::new(StatusCode::BAD_REQUEST, err.to_string()),
        Error::Database(err) => {
            tracing::error!(%err, "couldn't save the time zone");
            ApiError::server_problem()
        }
    })
}

fn admins_only(me: &SignedIn) -> Result<(), ApiError> {
    if me.user.role.is_admin() {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Only admins can change the server's time zone.",
        ))
    }
}

/// `GET /api/server/time-zone`: the time zone in use.
async fn time_zone(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
) -> Result<Json<TimeZoneView>, ApiError> {
    admins_only(&me)?;
    let time_zones = state
        .time_zones
        .as_ref()
        .ok_or_else(ApiError::server_problem)?;
    Ok(Json(time_zones.into()))
}

#[derive(Deserialize)]
struct NewTimeZone {
    name: String,
}

/// `PUT /api/server/time-zone`: chooses the time zone. Schedules that are
/// already waiting, such as tonight's backup, move with it.
async fn choose(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Json(request): Json<NewTimeZone>,
) -> Result<Json<TimeZoneView>, ApiError> {
    admins_only(&me)?;
    let time_zones = state
        .time_zones
        .as_ref()
        .ok_or_else(ApiError::server_problem)?;
    let before = set(time_zones, &request.name).await?;
    let name = time_zones.name();
    if before.as_deref() != Some(name.as_str()) {
        tracing::info!(user = %me.user.id, %name, "changed the server's time zone");
        let event = NewEvent::new(Action::TimeZoneChanged)
            .details(serde_json::json!({ "from": before, "to": name }));
        log::record(&state, &me, event).await;
    }
    Ok(Json(time_zones.into()))
}
