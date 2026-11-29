//! Instance announcements in an `AccessStore`: increasing ids, listed newest first in pages, removed one at a time.

use super::{Access, at, user};
use crate::{NewAnnouncement, RenameOutcome};

fn new(title: &str, minute: i64) -> NewAnnouncement {
    NewAnnouncement {
        title: title.into(),
        link: None,
        created_by: user("root"),
        created_at: at(minute),
    }
}

pub async fn announcements_list_newest_first_in_pages_and_are_deleted_once(store: Access) {
    assert!(store.list_announcements(None, 10).await.unwrap().is_empty());
    let first = store.create_announcement(new("first", 1)).await.unwrap();
    let mut linked = new("second", 2);
    linked.link = Some("https://example.com/notes".into());
    let second = store.create_announcement(linked).await.unwrap();
    let third = store.create_announcement(new("third", 3)).await.unwrap();
    assert!(first.id < second.id && second.id < third.id);
    assert_eq!(second.link.as_deref(), Some("https://example.com/notes"));
    assert_eq!(
        (second.created_by.as_str(), second.created_at),
        ("root", at(2))
    );

    let all = store.list_announcements(None, 10).await.unwrap();
    assert_eq!(all, [third.clone(), second.clone(), first.clone()]);
    let page = store.list_announcements(None, 2).await.unwrap();
    assert_eq!(page, [third.clone(), second.clone()]);
    let rest = store.list_announcements(Some(second.id), 2).await.unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0], first);

    assert_eq!(
        store.delete_announcement(second.id).await.unwrap(),
        Some(second.clone())
    );
    assert_eq!(store.delete_announcement(second.id).await.unwrap(), None);
    let all = store.list_announcements(None, 10).await.unwrap();
    assert_eq!(all, [third.clone(), first]);

    let fourth = store.create_announcement(new("fourth", 4)).await.unwrap();
    assert!(fourth.id > third.id, "a deleted id is not reused");
}

pub async fn an_announcement_follows_its_authors_rename(store: Access) {
    store.create_user(&user("root"), at(0)).await.unwrap();
    let made = store.create_announcement(new("hello", 1)).await.unwrap();
    assert!(matches!(
        store
            .rename_account(&user("root"), &user("admin"), at(2), &[])
            .await
            .unwrap(),
        RenameOutcome::Renamed { .. }
    ));
    let listed = store.list_announcements(None, 10).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, made.id);
    assert_eq!(listed[0].created_by, user("admin"));
}
