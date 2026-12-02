//! Groups (decision 35): named sets of people, which admins make in the
//! **Groups** card on the **People** page in Settings.
//!
//! Anyone signed in can list the groups and who's in them, as they can list
//! people to share with. Making, renaming, changing, and deleting a group
//! is for admins, on the home network, like the rest of People. **Everyone**
//! is built in and can't be changed.

use accordion_core::identity::Group;
use accordion_module::auth::actor;
use accordion_module::{ApiError, Authenticated};
use accordion_types::{GroupId, UserId};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::people::{check_admin, check_recent};

/// What anyone signed in can read.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/groups", get(list))
}

/// What admins change, which answers only on the home network.
pub fn admin_routes() -> Router<AppState> {
    Router::new()
        .route("/api/groups", post(make))
        .route("/api/groups/{id}", axum::routing::delete(delete_group))
        .route("/api/groups/{id}/name", put(rename))
        .route("/api/groups/{id}/members", put(set_members))
}

#[derive(Serialize)]
struct GroupView {
    id: GroupId,
    name: String,
    /// Whether it's the built-in **Everyone**.
    everyone: bool,
    /// Who's in it, by name.
    members: Vec<UserId>,
    created_at: String,
    /// How many items are shared with it, so an admin knows what deleting
    /// it takes away.
    shared: usize,
}

impl GroupView {
    async fn new(state: &AppState, group: Group) -> Result<Self, ApiError> {
        let shared = match &state.storage {
            Some(storage) => storage.group_share_count(group.id).await?,
            None => 0,
        };
        Ok(Self {
            id: group.id,
            name: group.name,
            everyone: group.everyone,
            members: group.members,
            created_at: group.created_at,
            shared,
        })
    }
}

/// `GET /api/groups`: every group, **Everyone** first, then by name.
async fn list(
    State(state): State<AppState>,
    Authenticated(_me): Authenticated,
) -> Result<Json<Vec<GroupView>>, ApiError> {
    let groups = state.identity.groups().await?;
    let mut views = Vec::with_capacity(groups.len());
    for group in groups {
        views.push(GroupView::new(&state, group).await?);
    }
    Ok(Json(views))
}

#[derive(Deserialize)]
struct NewGroup {
    name: String,
    #[serde(default)]
    members: Vec<UserId>,
}

/// `POST /api/groups`: makes a group.
async fn make(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Json(new): Json<NewGroup>,
) -> Result<(StatusCode, Json<GroupView>), ApiError> {
    check_admin(&me)?;
    check_recent(&me)?;
    let group = state
        .identity
        .acting_as(actor(&me))
        .make_group(&new.name, &new.members)
        .await?;
    tracing::info!(user = %me.user.id, group = %group.id, "made a group");
    Ok((
        StatusCode::CREATED,
        Json(GroupView::new(&state, group).await?),
    ))
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

/// `PUT /api/groups/{id}/name`: renames a group.
async fn rename(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Path(id): Path<GroupId>,
    Json(body): Json<Name>,
) -> Result<Json<GroupView>, ApiError> {
    check_admin(&me)?;
    check_recent(&me)?;
    let group = state
        .identity
        .acting_as(actor(&me))
        .rename_group(id, &body.name)
        .await?;
    Ok(Json(GroupView::new(&state, group).await?))
}

#[derive(Deserialize)]
struct Members {
    members: Vec<UserId>,
}

/// `PUT /api/groups/{id}/members`: sets who's in a group.
async fn set_members(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Path(id): Path<GroupId>,
    Json(body): Json<Members>,
) -> Result<Json<GroupView>, ApiError> {
    check_admin(&me)?;
    check_recent(&me)?;
    let group = state
        .identity
        .acting_as(actor(&me))
        .set_group_members(id, &body.members)
        .await?;
    Ok(Json(GroupView::new(&state, group).await?))
}

/// `DELETE /api/groups/{id}`: deletes a group. Its members stay.
async fn delete_group(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Path(id): Path<GroupId>,
) -> Result<StatusCode, ApiError> {
    check_admin(&me)?;
    check_recent(&me)?;
    state
        .identity
        .acting_as(actor(&me))
        .delete_group(id)
        .await?;
    tracing::info!(user = %me.user.id, group = %id, "deleted a group");
    Ok(StatusCode::NO_CONTENT)
}
