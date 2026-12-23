//! The SQLite database: opening it and keeping its schema up to date.

use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};

/// Used when `DATABASE_URL` is unset. Relative to the working directory, like
/// `STATIC_DIR`, and created on first run.
pub const DEFAULT_URL: &str = "sqlite://poker.db";

/// Opens the database at `url` (creating the file if needed) and applies any
/// migrations it hasn't had yet.
pub async fn connect(url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    // An in-memory database lives only as long as its connection, so every
    // connection in a pool would see a different, empty one.
    let max_connections = if url.contains(":memory:") { 1 } else { 5 };
    let pool = SqlitePoolOptions::new()
        .max_connections(max_connections)
        .connect_with(options)
        .await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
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
}
