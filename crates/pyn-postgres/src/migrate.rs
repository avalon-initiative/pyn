//! Schema migrations at start, tolerating those a newer release applied (decision #1821).

use pyn_core::{PynError, Result};
use sqlx::{PgConnection, PgPool};

use std::time::Duration;

use crate::db;

/// Checksums of migrations edited after a release applied them (version, old SHA-384 hex); the row is rewritten, any other change is refused.
const REPLACED: &[(i64, &str)] = &[
    (
        112,
        "615a9a07c221a4a3f1ecd2fa0f3b197937406dfa00b59e647fd250e4b32dc45083edf59a041cabd2a1eb9ebc065a34a6",
    ),
    (
        117,
        "78652fea0bd087863c672170f5e8ee8b6b828901b5fdff3ef2bb9642cc88ad800951bc258a1469c799511626db945c67",
    ),
];

async fn accept_replaced(
    conn: &mut PgConnection,
    migrator: &sqlx::migrate::Migrator,
) -> Result<()> {
    let exists: Option<String> = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations')::text")
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    if exists.is_none() {
        return Ok(());
    }
    for (version, old) in REPLACED {
        let Some(current) = migrator.iter().find(|m| m.version == *version) else {
            continue;
        };
        sqlx::query(
            "UPDATE _sqlx_migrations SET checksum = $1 WHERE version = $2 AND checksum = decode($3, 'hex')",
        )
        .bind(current.checksum.as_ref())
        .bind(version)
        .bind(old)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

/// Indexes built `CONCURRENTLY`; one a failed build left INVALID is dropped so its migration builds it again.
const CONCURRENT_INDEXES: &[&str] = &[
    "revisions_repo_history_no",
    "locks_owner_idx",
    "revisions_author_lower_idx",
    "audit_events_actor_lower_idx",
];

/// Takes the migration lock by polling, so a waiter holds no snapshot for `CREATE INDEX CONCURRENTLY` to wait on.
async fn lock(pool: &PgPool) -> Result<sqlx::pool::PoolConnection<sqlx::Postgres>> {
    let mut conn = pool.acquire().await.map_err(db)?;
    while !sqlx::query_scalar::<_, bool>(
        "SELECT pg_try_advisory_lock(hashtextextended('pyn-migrate:' || current_schema(), 0))",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?
    {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(conn)
}

async fn drop_invalid_indexes(conn: &mut PgConnection) -> Result<()> {
    let invalid: Vec<String> = sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
         WHERE NOT i.indisvalid AND c.relname = ANY($1) AND c.relnamespace = current_schema()::regnamespace",
    )
    .bind(CONCURRENT_INDEXES)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for name in invalid {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP INDEX CONCURRENTLY IF EXISTS \"{name}\""
        )))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

/// Applies the pending migrations and returns the applied ones this build lacks. A known one's checksum must still match.
pub(crate) async fn run(pool: &PgPool) -> Result<Vec<(i64, String)>> {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_ignore_missing(true).set_locking(false);
    let mut guard = lock(pool).await?;
    let unknown = async {
        accept_replaced(&mut guard, &migrator).await?;
        drop_invalid_indexes(&mut guard).await?;
        migrator
            .run(&mut *guard)
            .await
            .map_err(|e| PynError::Storage(e.to_string()))?;
        let known: Vec<i64> = migrator.iter().map(|m| m.version).collect();
        let unknown: Vec<(i64, String)> = sqlx::query_as(
            "SELECT version, description FROM _sqlx_migrations WHERE version <> ALL($1) ORDER BY version",
        )
        .bind(known)
        .fetch_all(&mut *guard)
        .await
        .map_err(db)?;
        Ok::<_, PynError>(unknown)
    }
    .await;
    let _ = sqlx::query("SELECT pg_advisory_unlock_all()")
        .execute(&mut *guard)
        .await;
    let unknown = unknown?;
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

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs PYN_DATABASE_URL"]
    async fn the_replaced_checksum_of_migration_112_is_accepted() {
        let store = newer_database().await;
        sqlx::query("UPDATE _sqlx_migrations SET checksum = decode($1, 'hex') WHERE version = 112")
            .bind(REPLACED[0].1)
            .execute(store.pool())
            .await
            .unwrap();
        run(store.pool()).await.unwrap();
    }

    async fn scratch_pools(count: usize, max: u32) -> (PgPool, String, Vec<PgPool>) {
        let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
        let schema = format!(
            "pyn_test_mig_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let admin = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA \"{schema}\"")))
            .execute(&admin)
            .await
            .unwrap();
        let mut pools = Vec::new();
        for _ in 0..count {
            let stmt = format!("SET search_path TO \"{schema}\"");
            pools.push(
                sqlx::postgres::PgPoolOptions::new()
                    .max_connections(max)
                    .after_connect(move |conn, _| {
                        let stmt = stmt.clone();
                        Box::pin(async move {
                            sqlx::query(sqlx::AssertSqlSafe(stmt)).execute(conn).await?;
                            Ok(())
                        })
                    })
                    .connect(&url)
                    .await
                    .unwrap(),
            );
        }
        (admin, schema, pools)
    }

    async fn drop_scratch(admin: &PgPool, schema: &str) {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP SCHEMA \"{schema}\" CASCADE"
        )))
        .execute(admin)
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs PYN_DATABASE_URL"]
    async fn two_migrators_at_once_both_finish() {
        let (admin, schema, pools) = scratch_pools(2, 3).await;
        let (a, b) = tokio::time::timeout(Duration::from_secs(120), async {
            tokio::join!(run(&pools[0]), run(&pools[1]))
        })
        .await
        .expect("the migrators hang");
        a.unwrap();
        b.unwrap();
        drop_scratch(&admin, &schema).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs PYN_DATABASE_URL"]
    async fn migrating_needs_only_one_connection() {
        let (admin, schema, pools) = scratch_pools(1, 1).await;
        tokio::time::timeout(Duration::from_secs(20), run(&pools[0]))
            .await
            .expect("migrating waits for a second connection")
            .unwrap();
        drop_scratch(&admin, &schema).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs PYN_DATABASE_URL"]
    async fn an_invalid_index_is_rebuilt() {
        let store = newer_database().await;
        for stmt in [
            "DROP INDEX locks_owner_idx",
            "INSERT INTO locks (repo, path, owner, acquired_at, expires_at) VALUES
               ('r', 'a', 'o', now(), now()), ('r', 'b', 'o', now(), now())",
            "DELETE FROM _sqlx_migrations WHERE version = 123",
        ] {
            sqlx::query(stmt).execute(store.pool()).await.unwrap();
        }
        sqlx::query("CREATE UNIQUE INDEX CONCURRENTLY locks_owner_idx ON locks (owner)")
            .execute(store.pool())
            .await
            .unwrap_err();
        run(store.pool()).await.unwrap();
        let valid: bool = sqlx::query_scalar(
            "SELECT indisvalid FROM pg_index WHERE indexrelid = 'locks_owner_idx'::regclass",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert!(valid);
    }
}
