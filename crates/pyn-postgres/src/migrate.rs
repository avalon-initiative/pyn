//! Schema migrations at start, tolerating those a newer release applied (decision #1821).

use pyn_core::{PynError, Result};
use sqlx::PgPool;

use crate::db;

/// Applies the pending migrations and returns the applied ones this build lacks. A known one's checksum must still match.
pub(crate) async fn run(pool: &PgPool) -> Result<Vec<(i64, String)>> {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_ignore_missing(true);
    migrator
        .run(pool)
        .await
        .map_err(|e| PynError::Storage(e.to_string()))?;
    let known: Vec<i64> = migrator.iter().map(|m| m.version).collect();
    let unknown: Vec<(i64, String)> = sqlx::query_as(
        "SELECT version, description FROM _sqlx_migrations WHERE version <> ALL($1) ORDER BY version",
    )
    .bind(known)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    if !unknown.is_empty() {
        let names: Vec<String> = unknown
            .iter()
            .map(|(version, description)| format!("{version} ({description})"))
            .collect();
        tracing::warn!(
            migrations = names.join(", "),
            "the database has migrations this server does not know, applied by a newer release; starting without them"
        );
    }
    Ok(unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PgMetadataStore;

    async fn newer_database() -> PgMetadataStore {
        let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
        let store = PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap();
        for stmt in [
            "CREATE TABLE from_a_newer_release (id bigint)",
            "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
             VALUES (999999, 'from a newer release', true, '\\x00', 0)",
        ] {
            sqlx::query(stmt).execute(store.pool()).await.unwrap();
        }
        store
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs PYN_DATABASE_URL"]
    async fn a_database_migrated_by_a_newer_release_still_starts() {
        let store = newer_database().await;
        PgMetadataStore::from_pool(store.pool().clone())
            .await
            .unwrap();
        assert_eq!(
            run(store.pool()).await.unwrap(),
            [(999_999, "from a newer release".to_string())]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs PYN_DATABASE_URL"]
    async fn a_changed_known_migration_is_still_refused() {
        let store = newer_database().await;
        sqlx::query("UPDATE _sqlx_migrations SET checksum = '\\x00' WHERE version = 1")
            .execute(store.pool())
            .await
            .unwrap();
        let error = run(store.pool()).await.unwrap_err().to_string();
        assert!(error.contains("migration 1 "), "{error}");
    }
}
