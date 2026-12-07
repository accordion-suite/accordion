//! The server's name (decision 39 in `docs/decisions`), such as
//! "Riverside": what people see when they sign in, on the welcome, and on
//! the page for setting a password. The owner chooses it during setup, and
//! admins can change it in Settings.
//!
//! It isn't the server's address, the DNS name devices reach it at, which
//! the gateway keeps. A server set up before names existed has none, and
//! shows "Accordion" instead.

use accordion_core::db::rusqlite::OptionalExtension;
use accordion_core::db::{self, Database, Migration};
use accordion_core::events::{Action, NewEvent};
use accordion_core::live::{Audience, Hint};
use accordion_module::{ApiError, Authenticated};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::{AppState, log};

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "server name",
    sql: "
    -- One row, made when the owner names the server during setup, or when
    -- an admin names one that was set up before names existed.
    CREATE TABLE server_name (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        name TEXT NOT NULL,
        changed_at TEXT NOT NULL
    ) STRICT;
    ",
}];

/// The most characters a name can have. It sits in headings such as
/// "Welcome to Riverside, Sam", so it has to fit beside a person's name.
pub const MAX_LEN: usize = 50;

/// The live hint that the name changed, for everyone, so open tabs show
/// the new one.
const NAME_HINT: &str = "server.name";

/// Where the name is kept. Cloning it is cheap.
#[derive(Clone)]
pub struct ServerNames {
    db: Database,
}

impl ServerNames {
    pub async fn open(db: Database) -> Result<Self, db::Error> {
        db.migrate("server_name", MIGRATIONS).await?;
        Ok(Self { db })
    }

    /// The name, or `None` for a server that hasn't been named.
    pub async fn get(&self) -> Result<Option<String>, db::Error> {
        self.db
            .read(|conn| {
                Ok(conn
                    .query_row("SELECT name FROM server_name", [], |row| row.get(0))
                    .optional()?)
            })
            .await
    }

    /// Keeps `name`, which [`check`] has passed, and returns the one it
    /// replaced.
    pub async fn set(&self, name: String) -> Result<Option<String>, db::Error> {
        self.db
            .write(move |tx| {
                let before: Option<String> = tx
                    .query_row("SELECT name FROM server_name", [], |row| row.get(0))
                    .optional()?;
                tx.execute(
                    "INSERT INTO server_name (id, name, changed_at)
                     VALUES (1, ?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                     ON CONFLICT (id) DO UPDATE
                     SET name = excluded.name, changed_at = excluded.changed_at",
                    [&name],
                )?;
                Ok(before)
            })
            .await
    }
}

/// The name as it's kept: without spaces at either end, and not empty, too
/// long, or broken over lines.
pub fn check(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Enter a name for the server.",
        ));
    }
    if name.chars().count() > MAX_LEN {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("Use {MAX_LEN} characters or fewer for the server's name."),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "The server's name can't have line breaks or tabs.",
        ));
    }
    Ok(name.to_owned())
}

/// Reads the name for a page, where showing "Accordion" beats failing.
pub(crate) async fn name_of(state: &AppState) -> Option<String> {
    let names = state.server_name.as_ref()?;
    names.get().await.unwrap_or_else(|err| {
        tracing::warn!(%err, "couldn't read the server's name");
        None
    })
}

/// For anyone, signed in or not: the sign-in page shows the name.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/server", get(server))
}

/// For admins on the home network, like the other server settings.
pub fn admin_routes() -> Router<AppState> {
    Router::new().route("/api/server/name", put(rename))
}

#[derive(Serialize)]
pub(crate) struct ServerView {
    /// `None` for a server that hasn't been named, which the pages show as
    /// "Accordion".
    name: Option<String>,
}

/// `GET /api/server`: the server's name.
async fn server(State(state): State<AppState>) -> Json<ServerView> {
    Json(ServerView {
        name: name_of(&state).await,
    })
}

#[derive(Deserialize)]
struct NewName {
    name: String,
}

/// `PUT /api/server/name`: renames the server.
async fn rename(
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    Json(request): Json<NewName>,
) -> Result<Json<ServerView>, ApiError> {
    if !me.user.role.is_admin() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Only admins can rename the server.",
        ));
    }
    let names = state
        .server_name
        .as_ref()
        .ok_or_else(ApiError::server_problem)?;
    let name = check(&request.name)?;
    let before = names.set(name.clone()).await.map_err(|err| {
        tracing::error!(%err, "couldn't save the server's name");
        ApiError::server_problem()
    })?;
    if before.as_deref() != Some(name.as_str()) {
        tracing::info!(user = %me.user.id, "renamed the server");
        let event = NewEvent::new(Action::ServerRenamed)
            .details(serde_json::json!({ "from": before, "to": name }));
        log::record(&state, &me, event).await;
        tell_everyone(&state).await;
    }
    Ok(Json(ServerView { name: Some(name) }))
}

/// Tells everyone's open tabs the name changed. Everyone sees it.
async fn tell_everyone(state: &AppState) {
    let Some(live) = &state.live else {
        return;
    };
    match state.identity.members().await {
        Ok(members) => live.send(Hint {
            kind: NAME_HINT,
            id: None,
            audience: Audience::People(members.into_iter().map(|m| m.user.id).collect()),
        }),
        Err(err) => tracing::warn!(%err, "couldn't list people to tell about the server's name"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_one_name_and_says_what_it_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("accordion.db")).unwrap();
        let names = ServerNames::open(db).await.unwrap();
        assert_eq!(names.get().await.unwrap(), None);
        assert_eq!(names.set("Riverside".into()).await.unwrap(), None);
        assert_eq!(
            names.set("Acme Design".into()).await.unwrap().as_deref(),
            Some("Riverside")
        );
        assert_eq!(names.get().await.unwrap().as_deref(), Some("Acme Design"));
    }

    #[test]
    fn checks_names() {
        assert_eq!(check("  Riverside ").unwrap(), "Riverside");
        assert_eq!(check("Ōtautahi 🏡").unwrap(), "Ōtautahi 🏡");
        assert!(check("   ").is_err());
        assert!(check("Two\nlines").is_err());
        assert!(check(&"x".repeat(MAX_LEN)).is_ok());
        assert!(check(&"é".repeat(MAX_LEN + 1)).is_err());
    }
}
