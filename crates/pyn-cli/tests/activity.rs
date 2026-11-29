//! `pyn activity`: recent events across the account's repositories, as a table and as `--json`.

use crate::common;

use common::{cell_rows, start};
use serde_json::Value;

#[test]
fn activity_lists_recent_events_newest_first() {
    let env = start();
    env.seed("alice", "Source/a.cpp", "a", None);
    let home = env.dir("home");
    env.ok(&home, "alice", &["lock", "Content/m.umap"]);

    let rows = cell_rows(&env.ok(&home, "alice", &["activity"]));
    assert_eq!(
        rows[0],
        [
            "ID",
            "WHEN",
            "REPOSITORY",
            "ACTOR",
            "ACTION",
            "PATH",
            "DETAIL"
        ]
    );
    assert_eq!(rows[1][3..6], ["alice", "checkout", "Content/m.umap"]);
    assert!(
        rows.iter()
            .any(|r| r[4] == "checkin" && r[5] == "Source/a.cpp"),
        "{rows:?}"
    );

    let locks = cell_rows(&env.ok(&home, "alice", &["activity", "--kind", "lock"]));
    assert_eq!(locks.len(), 2, "{locks:?}");
    assert_eq!(
        env.ok(&home, "alice", &["activity", "--kind", "tag"])
            .trim(),
        "no recent activity"
    );

    let out = env.ok(&home, "alice", &["activity", "--limit", "1", "--json"]);
    let doc: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(doc["version"], 1);
    assert_eq!(doc["entries"][0]["kind"], "lock");
    assert_eq!(doc["entries"][0]["name"], "game");
    assert!(doc["next_before"].is_i64(), "{doc}");
}
