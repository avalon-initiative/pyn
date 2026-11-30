//! `pyn locks --all` and `pyn unlock --force --all`: locks across an owner's repositories, filtered, and their removal.

use crate::common;

use common::{cell_rows, start};

#[test]
fn locks_all_lists_every_repository_of_the_owner_with_the_path_last() {
    let env = start();
    let home = env.dir("home");
    env.ok(&home, "alice", &["repo", "create", "other", "--no-policy"]);
    env.ok(&home, "alice", &["lock", "Content/m.umap"]);
    env.ok(
        &home,
        "bob",
        &["--repo", "alice/other", "lock", "Content/x.umap"],
    );

    let all = cell_rows(&env.ok(&home, "alice", &["locks", "--all"]));
    assert_eq!(
        all[0],
        ["REPOSITORY", "HOLDER", "ACQUIRED", "EXPIRES", "PATH"]
    );
    let tail: Vec<_> = all[1..]
        .iter()
        .map(|r| (r[0].as_str(), r[1].as_str(), r[r.len() - 1].as_str()))
        .collect();
    assert_eq!(
        tail,
        [
            ("alice/game", "alice", "Content/m.umap"),
            ("alice/other", "bob", "Content/x.umap")
        ]
    );

    let bobs = cell_rows(&env.ok(
        &home,
        "carol",
        &["locks", "--all", "--owner", "alice", "--holder", "bob"],
    ));
    assert_eq!(bobs.len(), 2, "{bobs:?}");
    let named = cell_rows(&env.ok(&home, "alice", &["--repo", "game", "locks", "--all"]));
    assert_eq!(named.len(), 2, "--repo takes a name with --all: {named:?}");
    assert_eq!(
        env.ok(&home, "alice", &["locks", "--all", "--expiring"])
            .trim(),
        "no locks",
        "eight-hour leases are not within the default lead"
    );
    assert_eq!(
        cell_rows(&env.ok(&home, "alice", &["locks", "--all", "--expiring", "9h"])).len(),
        3
    );
    assert_eq!(
        cell_rows(&env.ok(&home, "alice", &["locks", "--all", "--older-than", "0m"])).len(),
        3
    );
    assert_eq!(
        env.ok(&home, "alice", &["locks", "--all", "--older-than", "1d"])
            .trim(),
        "no locks"
    );
    let doc: serde_json::Value =
        serde_json::from_str(&env.ok(&home, "alice", &["locks", "--all", "--json"])).unwrap();
    assert_eq!(doc["locks"][1]["lock"]["owner"], "bob", "{doc}");
    assert_eq!(doc["locks"][1]["name"], "other", "{doc}");

    let err = env.fails(&home, "alice", &["locks", "--all", "--older-than", "2x"]);
    assert!(err.contains("2x"), "{err}");
    env.fails(&home, "alice", &["locks", "--holder", "bob"]);
}

#[test]
fn unlock_force_all_asks_first_and_removes_what_the_filters_select() {
    let env = start();
    let home = env.dir("home");
    env.ok(&home, "alice", &["repo", "create", "other", "--no-policy"]);
    env.ok(&home, "alice", &["lock", "Content/m.umap"]);
    env.ok(
        &home,
        "bob",
        &["--repo", "alice/other", "lock", "Content/x.umap"],
    );
    env.ok(&home, "bob", &["lock", "Content/y.umap"]);

    let err = env.fails(
        &home,
        "alice",
        &["unlock", "--force", "--all", "--reason", "r"],
    );
    assert!(err.contains("--holder"), "{err}");
    let err = env.fails(
        &home,
        "alice",
        &[
            "unlock", "--force", "--all", "--holder", "bob", "--reason", "on leave",
        ],
    );
    assert!(err.contains("--yes"), "{err}");
    assert_eq!(
        cell_rows(&env.ok(&home, "alice", &["locks", "--all"])).len(),
        4,
        "nothing removed unasked"
    );

    let out = env.ok(
        &home,
        "alice",
        &[
            "unlock", "--force", "--all", "--holder", "bob", "--reason", "on leave", "--yes",
        ],
    );
    assert!(
        out.contains("removed bob's lock on alice/game: Content/y.umap"),
        "{out}"
    );
    assert!(
        out.contains("removed bob's lock on alice/other: Content/x.umap"),
        "{out}"
    );
    let left = cell_rows(&env.ok(&home, "alice", &["locks", "--all"]));
    assert_eq!(left.len(), 2, "{left:?}");
    assert_eq!(left[1][1], "alice");

    let audit = env.ok(&home, "alice", &["audit", "--action", "force_unlock"]);
    assert!(audit.contains("on leave"), "{audit}");
    assert_eq!(
        env.ok(
            &home,
            "alice",
            &[
                "unlock", "--force", "--all", "--holder", "bob", "--reason", "again", "--yes"
            ]
        )
        .trim(),
        "no locks match"
    );
}
