//! `/api/session`: sign in, check who's signed in, and sign out.

use accordion_core::events::{Actor, Via};
use accordion_core::identity::{Appearance, AuthMethod, Client, Session, SignedIn, User};
use accordion_types::{Role, SessionId, UserId};
use axum::Json;
use axum::extract::State;
use axum::http::header::{SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::account::AppearanceView;
use crate::device;
use crate::network::Connection;
use accordion_module::ApiError;
use accordion_module::auth::{self, Authenticated};

#[derive(Deserialize)]
pub struct SignInRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
pub struct SessionResponse {
    user: UserView,
    session: SessionView,
    /// Whether the admin pages open for this user on this connection, so the
    /// web app links to them only where they'd work.
    admin_pages: bool,
    /// The modules that are on and live in the web app, such as `drive`
    /// and `notes`, so it shows only those.
    modules: Vec<&'static str>,
    /// The style and color the app draws in (decision 36).
    appearance: AppearanceView,
    /// The server's name (decision 39), or `None` for one that hasn't been
    /// named, which the app shows as "Accordion".
    server_name: Option<String>,
    /// Whether to show the welcome, which each person sees once.
    welcome: bool,
}

#[derive(Serialize)]
struct UserView {
    id: UserId,
    username: String,
    display_name: String,
    role: Role,
}

#[derive(Serialize)]
struct SessionView {
    id: SessionId,
    device_name: String,
    created_at: String,
    last_used_at: String,
}

impl SessionResponse {
    /// `admin_pages_open` is whether the admin pages open on the request's
    /// connection, whoever's signed in.
    pub(crate) async fn new(
        state: &AppState,
        user: User,
        session: Session,
        admin_pages_open: bool,
    ) -> Self {
        let admin_pages = admin_pages_open && matches!(user.role, Role::Owner | Role::Admin);
        // Drawing in the default beats failing to sign in.
        let appearance = state
            .identity
            .appearance(user.id)
            .await
            .unwrap_or_else(|err| {
                tracing::warn!(%err, user = %user.id, "couldn't read the style and color");
                Appearance::default()
            });
        // Leaving the welcome out beats failing to sign in.
        let welcome = !state.identity.welcomed(user.id).await.unwrap_or_else(|err| {
            tracing::warn!(%err, user = %user.id, "couldn't read whether they've seen the welcome");
            true
        });
        Self {
            server_name: crate::server_name::name_of(state).await,
            welcome,
            admin_pages,
            appearance: appearance.into(),
            modules: state.modules.mounted().in_web_app(),
            user: UserView {
                id: user.id,
                username: user.username,
                display_name: user.display_name,
                role: user.role,
            },
            session: SessionView {
                id: session.id,
                device_name: session.device_name,
                created_at: session.created_at,
                last_used_at: session.last_used_at,
            },
        }
    }
}

/// `POST /api/session`: signs in with a username and password, and sets the
/// session cookie.
pub async fn sign_in(
    State(state): State<AppState>,
    connection: Connection,
    headers: HeaderMap,
    Json(request): Json<SignInRequest>,
) -> Result<Response, ApiError> {
    let from = connection.sign_in_from();
    let identity = state
        .identity
        .acting_as(Actor::visitor(Via::Web, from.address));
    let user = identity
        .check_password(&request.username, &request.password, from)
        .await?;
    let user_agent = headers.get(USER_AGENT).and_then(|ua| ua.to_str().ok());
    let (token, session) = identity
        .create_session(
            user.id,
            Client::Browser,
            &device::describe_browser(user_agent),
            AuthMethod::Password,
        )
        .await?;
    tracing::info!(user = %user.id, session = %session.id, "signed in");
    Ok((
        [(SET_COOKIE, auth::session_cookie(&token))],
        Json(
            SessionResponse::new(
                &state,
                user,
                session,
                state.admin_access.allows(Some(connection.0)),
            )
            .await,
        ),
    )
        .into_response())
}

/// `GET /api/session`: returns the signed-in user and their session.
pub async fn current(
    State(state): State<AppState>,
    Authenticated(SignedIn { user, session, .. }): Authenticated,
    connection: Connection,
) -> Json<SessionResponse> {
    Json(
        SessionResponse::new(
            &state,
            user,
            session,
            state.admin_access.allows(Some(connection.0)),
        )
        .await,
    )
}

#[derive(Deserialize)]
pub struct ConfirmRequest {
    password: String,
}

/// `POST /api/session/confirm`: checks the user's password again before a
/// sensitive action, such as creating an app password, and records it as a
/// recent sign-in for this session.
pub async fn confirm(
    State(state): State<AppState>,
    Authenticated(SignedIn { user, session, .. }): Authenticated,
    connection: Connection,
    Json(request): Json<ConfirmRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .identity
        .check_password(&user.username, &request.password, connection.sign_in_from())
        .await?;
    if !state
        .identity
        .confirm_session(user.id, session.id, AuthMethod::Password)
        .await?
    {
        return Err(ApiError::not_signed_in());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/session`: signs out this browser or app.
pub async fn sign_out(
    State(state): State<AppState>,
    me: Authenticated,
) -> Result<Response, ApiError> {
    let identity = state.identity.acting_as(me.actor());
    let Authenticated(SignedIn { user, session, .. }) = me;
    identity.sign_out(user.id, session.id).await?;
    tracing::info!(user = %user.id, session = %session.id, "signed out");
    Ok((
        StatusCode::NO_CONTENT,
        [(SET_COOKIE, auth::removal_cookie())],
    )
        .into_response())
}
