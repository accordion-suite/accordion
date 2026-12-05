//! People's pictures (decision 37 in `docs/decisions`): everyone's, for the
//! web app to draw beside names, each person's own choice, and an admin's
//! change to someone else's on People.
//!
//! An uploaded picture never reaches anyone as it was sent: libvips reads
//! it in the sandbox and writes a new file without its metadata, and only
//! that file is kept.

use std::collections::BTreeMap;

use accordion_core::identity::{NewPicture, Picture};
use accordion_core::live::{Audience, Hint};
use accordion_core::thumbnails::PictureError;
use accordion_module::auth::actor;
use accordion_module::{ApiError, Authenticated};
use accordion_types::UserId;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::people::manageable;

/// The live hint that someone's picture changed, for everyone, so open
/// tabs redraw it.
const PICTURES_HINT: &str = "people.pictures";

/// An upload is drawn by the browser at 512 pixels; it's kept at half that,
/// enough for the largest place a picture shows.
const KEPT_PIXELS: u32 = 256;

/// For anyone signed in, from anywhere.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/pictures", get(list))
        .route("/api/pictures/{id}", get(file))
        .route("/api/account/picture", put(set_mine).delete(remove_mine))
}

/// For admins, on the home network, like the rest of People.
pub fn admin_routes() -> Router<AppState> {
    Router::new().route(
        "/api/people/{id}/picture",
        put(set_theirs).delete(remove_theirs),
    )
}

/// A picture as the web app draws it: a preset by name, or the version of
/// an uploaded one, which goes in its address.
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum PictureView {
    Preset(String),
    Version(String),
}

impl From<Picture> for PictureView {
    fn from(picture: Picture) -> Self {
        match picture {
            Picture::Preset(name) => Self::Preset(name),
            Picture::Uploaded { version } => Self::Version(version),
        }
    }
}

/// `GET /api/pictures`: everyone's pictures, by account. People without
/// one are left out.
async fn list(
    State(state): State<AppState>,
    Authenticated(_me): Authenticated,
) -> Result<Json<BTreeMap<UserId, PictureView>>, ApiError> {
    let pictures = state.identity.pictures().await?;
    Ok(Json(
        pictures
            .into_iter()
            .map(|(id, picture)| (id, picture.into()))
            .collect(),
    ))
}

#[derive(Deserialize)]
struct Version {
    v: Option<String>,
}

/// `GET /api/pictures/{id}?v=…`: an uploaded picture. With the current
/// version in the address it never changes, so browsers keep it.
async fn file(
    State(state): State<AppState>,
    Authenticated(_me): Authenticated,
    Path(id): Path<UserId>,
    Query(version): Query<Version>,
) -> Result<Response, ApiError> {
    let file = state
        .identity
        .picture_file(id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let cache = if version.v.as_deref() == Some(file.version.as_str()) {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };
    let content_type =
        HeaderValue::from_str(&file.media_type).map_err(|_| ApiError::server_problem())?;
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
        ],
        file.bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
struct Preset {
    preset: String,
}

/// `PUT /api/account/picture`: a preset as `{"preset": "fox"}`, or a picture
/// as its bytes, at most 2 MB.
async fn set_mine(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PictureView>, ApiError> {
    let picture = new_picture(&state, &headers, body).await?;
    let picture = state.identity.set_picture(me.user.id, picture).await?;
    tell_everyone(&state).await;
    Ok(Json(picture.into()))
}

/// `DELETE /api/account/picture`: back to the initial.
async fn remove_mine(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
) -> Result<StatusCode, ApiError> {
    if state.identity.remove_picture(me.user.id).await? {
        tell_everyone(&state).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /api/people/{id}/picture`: as [`set_mine`], for someone an admin
/// manages. It's in the admin log.
async fn set_theirs(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Path(id): Path<UserId>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PictureView>, ApiError> {
    manageable(&state, &me, id).await?;
    let picture = new_picture(&state, &headers, body).await?;
    let picture = state
        .identity
        .acting_as(actor(&me))
        .set_picture(id, picture)
        .await?;
    tell_everyone(&state).await;
    tracing::info!(user = %me.user.id, target = %id, "changed someone's picture");
    Ok(Json(picture.into()))
}

/// `DELETE /api/people/{id}/picture`.
async fn remove_theirs(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Path(id): Path<UserId>,
) -> Result<StatusCode, ApiError> {
    manageable(&state, &me, id).await?;
    if state
        .identity
        .acting_as(actor(&me))
        .remove_picture(id)
        .await?
    {
        tell_everyone(&state).await;
        tracing::info!(user = %me.user.id, target = %id, "removed someone's picture");
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Reads a request's preset, or checks and shrinks its picture.
async fn new_picture(
    state: &AppState,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<NewPicture, ApiError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if content_type.starts_with("application/json") {
        let Preset { preset } = serde_json::from_slice(&body).map_err(|_| {
            ApiError::new(StatusCode::BAD_REQUEST, "Choose a picture from the list.")
        })?;
        return Ok(NewPicture::Preset(preset));
    }
    let Some(thumbnails) = &state.thumbnails else {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Pictures can't be uploaded right now. Try again in a minute.",
        ));
    };
    match thumbnails.shrink_picture(&body, KEPT_PIXELS).await {
        Ok(shrunk) => Ok(NewPicture::Uploaded {
            bytes: shrunk.contents,
            media_type: shrunk.content_type,
        }),
        Err(PictureError::NotAPicture) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "That file isn't a picture. Choose a JPEG, PNG, or WebP.",
        )),
        Err(PictureError::Failed(err)) => {
            tracing::warn!(%err, "couldn't shrink an uploaded picture");
            Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Accordion couldn't read that picture. Try another one.",
            ))
        }
    }
}

/// Tells everyone's open tabs to fetch the pictures again. Everyone sees
/// everyone's, so everyone hears.
async fn tell_everyone(state: &AppState) {
    let Some(live) = &state.live else {
        return;
    };
    match state.identity.members().await {
        Ok(members) => live.send(Hint {
            kind: PICTURES_HINT,
            id: None,
            audience: Audience::People(members.into_iter().map(|m| m.user.id).collect()),
        }),
        Err(err) => tracing::warn!(%err, "couldn't list people to tell about a picture"),
    }
}
