//! The SQLite database: opening it and keeping its schema up to date.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};

/// Used when `DATABASE_URL` is unset. Relative to the working directory, like
/// `STATIC_DIR`, and created on first run.
pub const DEFAULT_URL: &str = "sqlite://poker.db";

/// Opens the database at `url` (creating the file if needed) and applies any
/// migrations it hasn't had yet.
///
/// Servers starting at once against the same file take turns: SQLx's SQLite
/// migration lock does nothing, so without this two of them racing on a fresh
/// database can fail with `database is locked`.
pub async fn connect(url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    // An in-memory database is private to its connection, so nothing can race
    // it, and every connection in a pool would see a different, empty one.
    let in_memory = url.contains(":memory:");
    let _lock = if in_memory {
        None
    } else {
        Some(lock_for_startup(options.get_filename()).await?)
    };
    let pool = SqlitePoolOptions::new()
        .max_connections(if in_memory { 1 } else { 5 })
        .connect_with(options)
        .await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

/// Waits for an exclusive lock on a file next to the database, held until the
/// returned handle is dropped. Named so the `poker.db-*` ignore rule covers it.
async fn lock_for_startup(database: &Path) -> Result<File, sqlx::Error> {
    let mut path = PathBuf::from(database).into_os_string();
    path.push("-startup.lock");
    // Blocks until another server has finished starting, so wait off the
    // async workers.
    tokio::task::spawn_blocking(move || {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        file.lock()?;
        Ok(file)
    })
    .await
    .map_err(|err| sqlx::Error::Io(std::io::Error::other(err)))?
    .map_err(sqlx::Error::Io)
}

/// A fresh in-memory database with every migration applied, for tests.
#[cfg(test)]
pub async fn test_pool() -> SqlitePool {
    connect("sqlite::memory:").await.expect("in-memory database")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_apply_to_a_fresh_database() {
        let pool = test_pool().await;
        let applied: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(applied, i64::try_from(sqlx::migrate!().iter().count()).unwrap());
    }

    #[tokio::test]
    async fn connecting_again_leaves_an_up_to_date_database_alone() {
        let dir = std::env::temp_dir().join(format!("poker-db-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}", dir.join("poker.db").display());
        connect(&url).await.unwrap().close().await;
        connect(&url)
            .await
            .expect("second run finds nothing to migrate")
            .close()
            .await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Two servers starting at once against a database that doesn't exist yet
    // must both come up.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_first_connects_all_succeed() {
        for round in 0..20 {
            let dir = std::env::temp_dir().join(format!("poker-db-race-{}-{round}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let url = format!("sqlite://{}", dir.join("poker.db").display());
            let attempts: Vec<_> = (0..4).map(|_| tokio::spawn(connect_owned(url.clone()))).collect();
            for attempt in attempts {
                attempt
                    .await
                    .unwrap()
                    .expect("every concurrent connect succeeds")
                    .close()
                    .await;
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    async fn connect_owned(url: String) -> Result<SqlitePool, sqlx::Error> {
        connect(&url).await
    }
}
