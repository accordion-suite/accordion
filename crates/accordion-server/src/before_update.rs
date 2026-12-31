//! A copy of the database from before a new version's first start, where
//! umbrelOS installs updates (decision 27). umbrelOS has no rollback, so if a
//! new version's migrations go wrong, an admin can stop the app, put the copy
//! back as `accordion.db`, and run the version before.
//!
//! Elsewhere the update helper keeps a snapshot of its own (decision 12).

use std::io;
use std::path::{Path, PathBuf};

use accordion_core::db::{self, Database};

/// Names the version that last started with this data folder.
const STARTED: &str = "started-version";
/// The copy is `accordion-before-<version>.db`, named for the version that
/// was about to start.
const PREFIX: &str = "accordion-before-";
const SUFFIX: &str = ".db";
/// The copy's name while it's written, so a copy cut short never counts.
const PARTIAL: &str = ".partial";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Copy(#[from] db::Error),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// Copies the database into the data folder the first time `version` starts
/// with it, before anything migrates, and removes the copy an earlier
/// version made. `existed` says whether the database was there before it was
/// opened: a new one has nothing to keep. Returns the copy's path when it
/// made one.
///
/// A copy already there for `version` stays, so starting again after a
/// failed migration never replaces it with the half-migrated database.
pub async fn copy_database(
    db: &Database,
    data_dir: &Path,
    existed: bool,
    version: &str,
) -> Result<Option<PathBuf>, Error> {
    let started = data_dir.join(STARTED);
    match std::fs::read_to_string(&started) {
        Ok(last) if last.trim() == version => return Ok(None),
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let mut made = None;
    if existed {
        let copy = data_dir.join(format!("{PREFIX}{version}{SUFFIX}"));
        if !copy.exists() {
            let partial = data_dir.join(format!("{PREFIX}{version}{SUFFIX}{PARTIAL}"));
            db.copy_to(&partial).await?;
            std::fs::rename(&partial, &copy)?;
            made = Some(copy.clone());
        }
        remove_others(data_dir, &copy)?;
    }
    let written = data_dir.join(format!("{STARTED}{PARTIAL}"));
    std::fs::write(&written, format!("{version}\n"))?;
    std::fs::rename(&written, &started)?;
    Ok(made)
}

/// Removes copies, finished or not, other than `keep`.
fn remove_others(data_dir: &Path, keep: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(data_dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let ours = name.starts_with(PREFIX)
            && (name.ends_with(SUFFIX) || name.ends_with(&format!("{SUFFIX}{PARTIAL}")));
        if ours && path != keep {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn database(dir: &Path, note: &'static str) -> Database {
        let db = Database::open(&dir.join("accordion.db")).unwrap();
        db.write(move |tx| {
            tx.execute_batch("CREATE TABLE IF NOT EXISTS notes (text TEXT NOT NULL)")?;
            tx.execute("INSERT INTO notes (text) VALUES (?1)", [note])
        })
        .await
        .unwrap();
        db
    }

    fn notes(path: &Path) -> Vec<String> {
        let conn = db::rusqlite::Connection::open(path).unwrap();
        let mut statement = conn.prepare("SELECT text FROM notes").unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with("accordion.db"))
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_new_database_has_nothing_to_copy() {
        let dir = tempfile::tempdir().unwrap();
        let db = database(dir.path(), "first").await;
        let made = copy_database(&db, dir.path(), false, "0.9.0")
            .await
            .unwrap();
        assert_eq!(made, None);
        assert_eq!(names(dir.path()), ["started-version"]);
    }

    #[tokio::test]
    async fn each_new_version_copies_the_database_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = database(dir.path(), "before 0.9.0").await;
        // A data folder from before the copies began has no version file.
        let made = copy_database(&db, dir.path(), true, "0.9.0").await.unwrap();
        let copy = dir.path().join("accordion-before-0.9.0.db");
        assert_eq!(made.as_deref(), Some(copy.as_path()));
        assert_eq!(notes(&copy), ["before 0.9.0"]);

        // Starting the same version again copies nothing.
        db.write(|tx| tx.execute("INSERT INTO notes (text) VALUES ('on 0.9.0')", []))
            .await
            .unwrap();
        let made = copy_database(&db, dir.path(), true, "0.9.0").await.unwrap();
        assert_eq!(made, None);
        assert_eq!(notes(&copy), ["before 0.9.0"]);

        // The next version's copy replaces it.
        let made = copy_database(&db, dir.path(), true, "0.9.1").await.unwrap();
        let next = dir.path().join("accordion-before-0.9.1.db");
        assert_eq!(made.as_deref(), Some(next.as_path()));
        assert_eq!(notes(&next), ["before 0.9.0", "on 0.9.0"]);
        assert_eq!(
            names(dir.path()),
            ["accordion-before-0.9.1.db", "started-version"]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("started-version")).unwrap(),
            "0.9.1\n"
        );
    }

    #[tokio::test]
    async fn a_copy_already_made_for_this_version_stays() {
        let dir = tempfile::tempdir().unwrap();
        let db = database(dir.path(), "before 0.9.0").await;
        std::fs::write(dir.path().join("started-version"), "0.8.2\n").unwrap();
        // Copied, then stopped before the version file was written, and
        // the database changed since, such as by a migration that failed
        // partway.
        db.copy_to(&dir.path().join("accordion-before-0.9.0.db"))
            .await
            .unwrap();
        std::fs::write(dir.path().join("accordion-before-0.8.2.db.partial"), "").unwrap();
        db.write(|tx| tx.execute("INSERT INTO notes (text) VALUES ('half')", []))
            .await
            .unwrap();
        let made = copy_database(&db, dir.path(), true, "0.9.0").await.unwrap();
        assert_eq!(made, None);
        let copy = dir.path().join("accordion-before-0.9.0.db");
        assert_eq!(notes(&copy), ["before 0.9.0"]);
        assert_eq!(
            names(dir.path()),
            ["accordion-before-0.9.0.db", "started-version"]
        );
    }
}
