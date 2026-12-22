//! Repository-scoped rows key to their repository, and enum-like columns refuse values no release writes (#2492).

use chrono::Utc;
use pyn_core::{AccessStore, MetadataStore, RepoId, RepoRecord, RepoSettings, UserId, Visibility};
use pyn_postgres::{PgMetadataStore, REPO_KEYED};

async fn keyed() -> PgMetadataStore {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = PgMetadataStore::connect_in_scratch_schema(&url)
        .await
        .unwrap();
    for table in REPO_KEYED {
        let sql = format!(
            "ALTER TABLE {table} ADD CONSTRAINT {table}_repo_fk FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID"
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(store.pool())
            .await
            .unwrap();
    }
    store
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_row_of_a_missing_repository_is_refused() {
    let store = keyed().await;
    let lock = "INSERT INTO locks (repo, path, owner, acquired_at, expires_at) VALUES ('r1', 'a.bin', 'alice', now(), now() + interval '1 hour')";
    assert!(sqlx::query(lock).execute(store.pool()).await.is_err());

    let alice = UserId::new("alice");
    store.create_user(&alice, Utc::now()).await.unwrap();
    store
        .create_repo(RepoRecord {
            id: RepoId::new("r1"),
            owner: alice,
            name: "game".into(),
            visibility: Visibility::Private,
            settings: RepoSettings::default(),
            storage_cap: None,
            object_format: Default::default(),
            initial_policy: None,
            import_policy: None,
            created_at: Utc::now(),
            about: Default::default(),
            fork_of: None,
            restriction: None,
        })
        .await
        .unwrap();
    sqlx::query(lock).execute(store.pool()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn enum_like_columns_refuse_unknown_values() {
    let store = keyed().await;
    for sql in [
        "INSERT INTO users (id, kind, created_at) VALUES ('x', 'robot', now())",
        "INSERT INTO users (id, signup, created_at) VALUES ('y', 'maybe', now())",
        "INSERT INTO repositories (id, owner, name, visibility, lease_hours, created_at) VALUES ('r', 'x', 'n', 'secret', 8, now())",
        "INSERT INTO memberships (repo, user_id, role) VALUES ('r', 'x', 'boss')",
    ] {
        assert!(
            sqlx::query(sql).execute(store.pool()).await.is_err(),
            "{sql}"
        );
    }
}
