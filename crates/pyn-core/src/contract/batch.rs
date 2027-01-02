//! The reads of many repositories at once agree with their one-repository forms, in the order asked.

use std::collections::BTreeSet;

use super::{Access, at, user};
use crate::{Permission, RepoId, Role, RoleFacts, SocialFacts, WatchLevel};

pub async fn batched_access_reads_agree_with_the_single_ones(store: Access) {
    let (alice, bob, acme) = (user("alice"), user("bob"), user("acme"));
    for u in [&alice, &bob] {
        store.create_user(u, at(0)).await.unwrap();
    }
    store.create_org(&acme, &bob, at(0)).await.unwrap();
    let (game, tools, none) = (
        RepoId::new("game"),
        RepoId::new("tools"),
        RepoId::new("none"),
    );
    store.set_role(&game, &alice, Role::Reader).await.unwrap();
    store
        .set_base_role(&tools, &acme, Some(Role::Writer))
        .await
        .unwrap();
    store.add_star(&tools, &alice, at(1)).await.unwrap();
    store.add_star(&tools, &bob, at(1)).await.unwrap();
    store
        .set_watch(&game, &alice, WatchLevel::Ignore, at(1))
        .await
        .unwrap();
    store
        .set_watch(&game, &bob, WatchLevel::All, at(1))
        .await
        .unwrap();
    let granted: BTreeSet<_> = [Permission::Read].into();
    let held = store.role_definitions(&tools).await.unwrap();
    assert!(
        store
            .set_role_permissions(
                &tools,
                Role::Writer,
                held.get(Role::Writer),
                granted.clone()
            )
            .await
            .unwrap()
    );

    let asked = [
        (tools.clone(), acme.clone()),
        (none.clone(), alice.clone()),
        (game.clone(), alice.clone()),
    ];
    for who in [&alice, &bob] {
        let facts = store.role_facts(who, &asked).await.unwrap();
        for (found, (repo, owner)) in facts.iter().zip(&asked) {
            let single = RoleFacts {
                direct: store.role_of(repo, who).await.unwrap(),
                team: store.team_role_of(repo, who).await.unwrap(),
                org_role: store.org_role(owner, who).await.unwrap(),
                base: store.base_role(repo).await.unwrap(),
            };
            assert_eq!(*found, single, "{who} in {repo}");
        }
        assert_eq!(facts.len(), asked.len());
    }

    let mixed = [
        (alice.clone(), game.clone(), alice.clone()),
        (bob.clone(), tools.clone(), acme.clone()),
        (alice.clone(), tools.clone(), acme.clone()),
    ];
    let facts = store.role_facts_of(&mixed).await.unwrap();
    assert_eq!(facts.len(), mixed.len());
    for (found, (who, repo, owner)) in facts.iter().zip(&mixed) {
        let one = [(repo.clone(), owner.clone())];
        assert_eq!(*found, store.role_facts(who, &one).await.unwrap()[0]);
    }

    let ids = [tools.clone(), none.clone(), game.clone()];
    let defs = store.role_definitions_many(&ids).await.unwrap();
    assert_eq!(defs.len(), 3);
    assert_eq!(*defs[0].get(Role::Writer), granted);
    for (found, id) in defs.iter().zip(&ids) {
        let single = store.role_definitions(id).await.unwrap();
        for role in [Role::Reader, Role::Writer, Role::Admin] {
            assert_eq!(found.get(role), single.get(role), "{id}");
        }
    }

    let social = |stars, starred, watch, watchers| SocialFacts {
        stars,
        starred,
        watch,
        watchers,
    };
    assert_eq!(
        store.social_facts(&ids, Some(&alice)).await.unwrap(),
        [
            social(2, true, None, 0),
            social(0, false, None, 0),
            social(0, false, Some(WatchLevel::Ignore), 1),
        ]
    );
    assert_eq!(
        store.social_facts(&ids, None).await.unwrap()[0],
        social(2, false, None, 0)
    );
    assert!(store.social_facts(&[], None).await.unwrap().is_empty());
}
