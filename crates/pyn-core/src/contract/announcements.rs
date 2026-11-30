//! Instance announcements in an `AccessStore`: increasing ids, listed newest first in pages with expired ones left out
//! on request, read and edited by id, removed one at a time.

use super::{Access, at, user};
use crate::{AnnouncementEdit, NewAnnouncement, RenameOutcome};

fn new(title: &str, minute: i64) -> NewAnnouncement {
    NewAnnouncement {
        title: title.into(),
        body: None,
        link: None,
        created_by: user("root"),
        created_at: at(minute),
        expires_at: None,
    }
}

pub async fn announcements_list_newest_first_in_pages_and_are_deleted_once(store: Access) {
    assert!(
        store
            .list_announcements(None, 10, None)
            .await
            .unwrap()
            .is_empty()
    );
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

    let all = store.list_announcements(None, 10, None).await.unwrap();
    assert_eq!(all, [third.clone(), second.clone(), first.clone()]);
    let page = store.list_announcements(None, 2, None).await.unwrap();
    assert_eq!(page, [third.clone(), second.clone()]);
    let rest = store
        .list_announcements(Some(second.id), 2, None)
        .await
        .unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0], first);

    assert_eq!(
        store.delete_announcement(second.id).await.unwrap(),
        Some(second.clone())
    );
    assert_eq!(store.delete_announcement(second.id).await.unwrap(), None);
    let all = store.list_announcements(None, 10, None).await.unwrap();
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
    let listed = store.list_announcements(None, 10, None).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, made.id);
    assert_eq!(listed[0].created_by, user("admin"));
}

pub async fn expired_announcements_drop_out_of_a_live_listing_only(store: Access) {
    let kept = store.create_announcement(new("kept", 1)).await.unwrap();
    let mut soon = new("soon", 2);
    soon.expires_at = Some(at(10));
    let soon = store.create_announcement(soon).await.unwrap();
    let mut later = new("later", 3);
    later.expires_at = Some(at(20));
    let later = store.create_announcement(later).await.unwrap();
    assert_eq!(soon.expires_at, Some(at(10)));

    let live = |minute| {
        let store = store.clone();
        async move {
            store
                .list_announcements(None, 10, Some(at(minute)))
                .await
                .unwrap()
        }
    };
    assert_eq!(live(9).await, [later.clone(), soon.clone(), kept.clone()]);
    assert_eq!(
        live(10).await,
        [later.clone(), kept.clone()],
        "expiry is inclusive"
    );
    assert_eq!(live(20).await, std::slice::from_ref(&kept));
    let page = store
        .list_announcements(None, 1, Some(at(10)))
        .await
        .unwrap();
    assert_eq!(
        page,
        std::slice::from_ref(&later),
        "a page of live ones is full"
    );
    let older = store
        .list_announcements(Some(later.id), 1, Some(at(10)))
        .await
        .unwrap();
    assert_eq!(
        older,
        std::slice::from_ref(&kept),
        "an expired one between pages is skipped"
    );
    let all = store.list_announcements(None, 10, None).await.unwrap();
    assert_eq!(all, [later, soon.clone(), kept]);
    assert_eq!(store.announcement(soon.id).await.unwrap(), Some(soon));
    assert_eq!(store.announcement(i64::MAX).await.unwrap(), None);
}

pub async fn an_announcement_edit_changes_only_the_fields_it_names(store: Access) {
    let mut first = new("first", 1);
    first.body = Some("# Notes\n\nlong text".into());
    first.link = Some("https://example.com/a".into());
    first.expires_at = Some(at(60));
    let made = store.create_announcement(first).await.unwrap();

    let none = AnnouncementEdit::default();
    assert_eq!(
        store.update_announcement(made.id, &none).await.unwrap(),
        Some(made.clone())
    );

    let retitled = AnnouncementEdit {
        title: Some("renamed".into()),
        expires_at: Some(Some(at(120))),
        ..AnnouncementEdit::default()
    };
    let got = store
        .update_announcement(made.id, &retitled)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.title, "renamed");
    assert_eq!(got.body, made.body);
    assert_eq!(got.link, made.link);
    assert_eq!(got.expires_at, Some(at(120)));
    assert_eq!((got.created_by.as_str(), got.created_at), ("root", at(1)));

    let cleared = AnnouncementEdit {
        body: Some(None),
        link: Some(Some("https://example.com/b".into())),
        expires_at: Some(None),
        ..AnnouncementEdit::default()
    };
    let got = store
        .update_announcement(made.id, &cleared)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.title, "renamed");
    assert_eq!(got.body, None);
    assert_eq!(got.link.as_deref(), Some("https://example.com/b"));
    assert_eq!(got.expires_at, None);
    assert_eq!(store.announcement(made.id).await.unwrap(), Some(got));

    assert_eq!(
        store
            .update_announcement(made.id + 1000, &retitled)
            .await
            .unwrap(),
        None
    );
}
