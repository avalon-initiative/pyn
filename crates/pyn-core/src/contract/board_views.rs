//! Saved views every `MetadataStore` must satisfy.

use super::{Store, at, user};
use crate::PynError;
use crate::audit::Actor;
use crate::board::NewBoard;
use crate::board_view::{BOARD_VIEWS_MAX, SavedView, ViewEdit, ViewLayout, ViewSettings};
use crate::types::AccountId;

fn names(views: &[SavedView]) -> Vec<&str> {
    views.iter().map(|v| v.name.as_str()).collect()
}

pub async fn a_boards_views_keep_their_order_versions_and_settings(store: Store) {
    let boards = store.boards();
    let org = AccountId::new("o-acme");
    let alice = user("alice");
    let new = NewBoard {
        title: "plan".into(),
        description: String::new(),
        team: None,
        now: at(0),
    };
    boards
        .create_board(&org, new, Actor::from(&alice))
        .await
        .unwrap();
    assert!(boards.views(&org, 1).await.unwrap().is_empty());
    assert!(matches!(
        boards.views(&org, 2).await,
        Err(PynError::BoardNotFound(2))
    ));

    let settings = ViewSettings {
        layout: ViewLayout::Board,
        filter: "sprint:@current label:\"a b\"".into(),
        sort: Some("-updated".into()),
        group: Some("assignee".into()),
        slice: Some("repo".into()),
        hidden_fields: vec!["type".into()],
        column_order: vec!["title".into(), "status".into()],
    };
    let made = boards
        .create_view(&org, 1, "one", settings.clone(), at(1))
        .await
        .unwrap();
    assert_eq!((made.version, &made.settings), (1, &settings));
    let two = boards
        .create_view(&org, 1, "two", ViewSettings::default(), at(1))
        .await
        .unwrap();
    assert_eq!(
        boards.views(&org, 1).await.unwrap(),
        [made.clone(), two.clone()]
    );

    let edit = || ViewEdit {
        name: Some("first".into()),
        sort: Some(None),
        ..ViewEdit::default()
    };
    let (before, after) = boards
        .edit_view(&org, 1, made.id, 1, edit(), at(2))
        .await
        .unwrap();
    assert_eq!(before, made);
    assert_eq!((after.version, after.settings.sort.clone()), (2, None));
    assert_eq!(after.settings.filter, settings.filter);
    let stale = boards.edit_view(&org, 1, made.id, 1, edit(), at(3)).await;
    assert!(matches!(stale, Err(PynError::BoardViewStale(id)) if id == made.id));
    let (_, same) = boards
        .edit_view(&org, 1, made.id, 2, edit(), at(3))
        .await
        .unwrap();
    assert_eq!(same, after);
    let counted = ViewEdit {
        counts_unchanged: true,
        ..edit()
    };
    let (_, bumped) = boards
        .edit_view(&org, 1, made.id, 2, counted, at(3))
        .await
        .unwrap();
    assert_eq!((bumped.version, bumped.updated_at), (3, at(3)));
    assert_eq!(bumped.settings, after.settings);

    let (changed, ordered) = boards
        .reorder_views(&org, 1, &[two.id, made.id])
        .await
        .unwrap();
    assert!(changed);
    assert_eq!(names(&ordered), ["two", "first"]);
    assert_eq!(boards.views(&org, 1).await.unwrap(), ordered);
    for bad in [vec![two.id], vec![two.id, two.id], vec![two.id, made.id, 0]] {
        let refused = boards.reorder_views(&org, 1, &bad).await;
        assert!(
            matches!(refused, Err(PynError::InvalidRequest(_))),
            "{bad:?}"
        );
    }

    assert_eq!(
        boards.delete_view(&org, 1, two.id).await.unwrap().name,
        "two"
    );
    assert!(matches!(
        boards.delete_view(&org, 1, two.id).await,
        Err(PynError::BoardViewNotFound(_))
    ));
    for _ in 1..BOARD_VIEWS_MAX {
        boards
            .create_view(&org, 1, "more", ViewSettings::default(), at(4))
            .await
            .unwrap();
    }
    let over = boards
        .create_view(&org, 1, "more", ViewSettings::default(), at(4))
        .await;
    assert!(matches!(over, Err(PynError::InvalidRequest(_))));
    boards
        .delete_board(&org, 1, Actor::from(&alice), at(5))
        .await
        .unwrap();
    assert!(boards.views(&org, 1).await.is_err());
}
