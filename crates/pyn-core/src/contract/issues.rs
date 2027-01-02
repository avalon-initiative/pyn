//! Issues every `MetadataStore` must satisfy.

use std::sync::Arc;

use super::{
    Access, Store, at, harness, new_account, path, put_on, repo_record, session, user, who,
};
use crate::access::{OrgRole, Permission, Role};
use crate::audit::{Actor, AuditAction, AuditQuery, AuditScope, AuditStore};
use crate::issue::{
    AssignedTeam, CloseReason, ISSUE_ASSIGNEES_MAX, ISSUE_LABELS_MAX, IssueCaller, IssueComment,
    IssueEdit, IssueEventKind, IssueFilter, IssueHost, IssueOpeners, IssueRepos, IssueRights,
    IssueState, IssueStateChange, IssueStore, IssueType, IssueViewer, IssueVisibility, IssueWrite,
    LabelEdit, MilestoneEdit, MilestoneEvent, MilestoneEventKind, MilestoneFilter, MilestoneOwner,
    MilestoneScope, NewIssue, NewIssueComment, NewLabel, NewMilestone, SearchQuery,
};
use crate::memory::{MemoryAuditStore, MemoryObjectStore};
use crate::paging::ItemCursor;
use crate::service::{OpenIssue, OpenPull};
use crate::types::AccountId;
use crate::{
    AccessService, AccountDeletion, ManualClock, PynError, RenameOutcome, RepoId, TeamId, UserId,
};

use IssueViewer::{Outsider, Team};
use IssueVisibility::{Internal, Public};

fn repo() -> RepoId {
    RepoId::new("game")
}

fn own() -> MilestoneOwner {
    MilestoneOwner::Repository(repo())
}

/// The repository as `viewer` reads it.
fn readers(viewer: IssueViewer) -> IssueRepos {
    IssueRepos::one(&repo(), viewer)
}

fn by(user: &UserId) -> Actor<'_> {
    user.into()
}

fn new_issue(title: &str, visibility: IssueVisibility) -> NewIssue {
    NewIssue {
        title: title.into(),
        body: "body".into(),
        issue_type: IssueType::default(),
        visibility,
        author: user("alice"),
        acting_admin: None,
        now: at(0),
        labels: Vec::new(),
        assignees: Vec::new(),
    }
}

fn label(name: &str) -> NewLabel {
    NewLabel {
        name: name.into(),
        color: "ff0000".into(),
        description: String::new(),
    }
}

async fn comment(
    issues: &dyn IssueStore,
    number: u64,
    body: &str,
    visibility: IssueVisibility,
    minute: i64,
) -> IssueComment {
    let new = NewIssueComment {
        author: user("alice"),
        acting_admin: None,
        body: body.into(),
        visibility,
        now: at(minute),
    };
    issues
        .add_issue_comment(&repo(), number, new, Team)
        .await
        .unwrap()
}

async fn numbers(issues: &dyn IssueStore, filter: IssueFilter, viewer: IssueViewer) -> Vec<u64> {
    let listed = issues
        .list_issues(&repo(), &filter, viewer, None, 100)
        .await
        .unwrap();
    let count = issues.count_issues(&repo(), &filter, viewer).await.unwrap();
    assert_eq!(count, listed.len() as u64);
    listed.iter().map(|i| i.number).collect()
}

/// Answers the first role lookup and fails every later one.
#[derive(Default)]
struct RoleLookupOnce(std::sync::atomic::AtomicBool);

#[async_trait::async_trait]
impl IssueHost for RoleLookupOnce {
    async fn count_issue_write(&self, _: &UserId, _: IssueWrite, _: bool) -> crate::Result<()> {
        Ok(())
    }

    async fn holds_role(&self, _: &RepoId, _: &UserId) -> crate::Result<bool> {
        match self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
            true => Err(PynError::Storage("roles are unavailable".into())),
            false => Ok(true),
        }
    }

    async fn unassign_reopened(
        &self,
        _: &RepoId,
        _: u64,
        _: &[UserId],
        _: Actor<'_>,
    ) -> Vec<UserId> {
        Vec::new()
    }

    async fn assignable_team(&self, _: &RepoId, _: &str) -> crate::Result<Option<AssignedTeam>> {
        Ok(None)
    }

    async fn unassign_reopened_teams(&self, _: &RepoId, _: u64, _: Actor<'_>) -> Vec<TeamId> {
        Vec::new()
    }
}

pub async fn an_opened_issue_is_returned_when_its_role_check_fails(store: Store) {
    let h = harness(store);
    let role = [Permission::Read, Permission::Checkin]
        .into_iter()
        .collect();
    let caller = IssueCaller {
        who: Some(who("alice")),
        rights: IssueRights::of(&role),
        may_write: true,
        org: None,
        teams: false,
    };
    let req = OpenIssue {
        title: "t".into(),
        body: String::new(),
        issue_type: None,
        internal: false,
        template: None,
        labels: None,
        assignees: Some(vec!["al\0ice".into(), "bo\nb".into(), "alice".into()]),
    };
    let issue = h
        .svc
        .open_issue(&caller, req, &RoleLookupOnce::default())
        .await
        .unwrap();
    assert_eq!(issue.assignees, [user("alice")]);
}

pub async fn issues_and_pull_requests_number_apart(store: Store) {
    let h = harness(store);
    put_on(&h, "main", "alice", &path("Source/a.txt"), "a\n", None).await;
    h.svc
        .create_branch(&who("alice"), "f", Some("main"))
        .await
        .unwrap();
    put_on(&h, "f", "alice", &path("Source/b.txt"), "b\n", None).await;
    let issues = h.store.issues();
    let first = issues
        .create_issue(&repo(), new_issue("one", Public))
        .await
        .unwrap();
    assert_eq!(
        (first.number, first.state, &first.issue_type, first.comments),
        (1, IssueState::Open, &IssueType::Issue, 0)
    );
    let open = OpenPull {
        title: "t".into(),
        body: String::new(),
        draft: false,
        base: None,
        head: "f".into(),
    };
    assert_eq!(
        h.svc.open_pull(&who("alice"), open).await.unwrap().number,
        1
    );
    let epic = NewIssue {
        issue_type: IssueType::Epic,
        ..new_issue("two", Public)
    };
    let second = issues.create_issue(&repo(), epic).await.unwrap();
    assert_eq!((second.number, second.issue_type), (2, IssueType::Epic));
    assert!(issues.get_issue(&repo(), 3, Team).await.unwrap().is_none());
    let elsewhere = issues
        .create_issue(&RepoId::new("other"), new_issue("one", Public))
        .await
        .unwrap();
    assert_eq!(elsewhere.number, 1);
}

pub async fn an_outsider_sees_nothing_that_is_internal(store: Store) {
    let issues = store.issues();
    let repo = repo();
    for (title, visibility) in [("open", Public), ("secret", Internal)] {
        issues
            .create_issue(&repo, new_issue(title, visibility))
            .await
            .unwrap();
    }
    assert_eq!(numbers(issues, IssueFilter::default(), Team).await, [2, 1]);
    assert_eq!(numbers(issues, IssueFilter::default(), Outsider).await, [1]);
    assert!(
        issues
            .get_issue(&repo, 2, Outsider)
            .await
            .unwrap()
            .is_none()
    );

    let shown = comment(issues, 1, "for all", Public, 1).await;
    let hidden = comment(issues, 1, "for the team", Internal, 2).await;
    let under_secret = comment(issues, 2, "on a secret", Public, 3).await;
    let seen = issues.get_issue(&repo, 1, Outsider).await.unwrap().unwrap();
    assert_eq!((seen.comments, seen.updated_at), (1, at(1)));
    let team = issues.get_issue(&repo, 1, Team).await.unwrap().unwrap();
    assert_eq!(team.comments, 2);
    let listed = issues
        .list_issue_comments(&repo, 1, Outsider, None, 100)
        .await
        .unwrap();
    assert_eq!(listed, std::slice::from_ref(&shown));
    for (number, id) in [(1, hidden.id), (2, under_secret.id)] {
        let got = issues.get_issue_comment(&repo, number, id, Outsider).await;
        assert_eq!(got.unwrap(), None);
    }

    let refused = [
        issues
            .list_issue_comments(&repo, 2, Outsider, None, 100)
            .await
            .map(drop),
        issues
            .issue_events(&repo, 2, Outsider, None, 100)
            .await
            .map(drop),
        issues
            .add_issue_comment(
                &repo,
                2,
                NewIssueComment {
                    author: user("eve"),
                    acting_admin: None,
                    body: "hi".into(),
                    visibility: Public,
                    now: at(4),
                },
                Outsider,
            )
            .await
            .map(drop),
    ];
    for r in refused {
        assert!(matches!(r, Err(PynError::IssueNotFound(2))), "{r:?}");
    }
    let forced = NewIssueComment {
        author: user("eve"),
        acting_admin: None,
        body: "hi".into(),
        visibility: Internal,
        now: at(5),
    };
    let forced = issues
        .add_issue_comment(&repo, 1, forced, Outsider)
        .await
        .unwrap();
    assert_eq!(forced.visibility, Public);

    let alice = user("alice");
    issues
        .delete_issue_comment(&repo, 1, hidden.id, by(&alice), at(6), Team)
        .await
        .unwrap();
    let hide = IssueEdit {
        visibility: Some(Internal),
        ..Default::default()
    };
    let show = IssueEdit {
        visibility: Some(Public),
        ..Default::default()
    };
    for edit in [hide, show] {
        issues
            .edit_issue(&repo, 1, edit, by(&alice), at(7), Team)
            .await
            .unwrap();
    }
    let events = |viewer| issues.issue_events(&repo, 1, viewer, None, 100);
    assert_eq!(events(Team).await.unwrap().len(), 3);
    assert_eq!(events(Outsider).await.unwrap(), []);
}

pub async fn what_happens_to_an_internal_issue_stays_internal_once_published(store: Store) {
    let issues = store.issues();
    let repo = repo();
    let alice = user("alice");
    let actor = by(&alice);
    issues
        .create_issue(&repo, new_issue("secret", Internal))
        .await
        .unwrap();
    let bug = issues.create_label(&repo, label("bug")).await.unwrap();
    let said = comment(issues, 1, "for all", Public, 1).await;
    let edit = |title: &str, visibility| IssueEdit {
        title: Some(title.into()),
        issue_type: Some(IssueType::Bug),
        visibility,
        ..Default::default()
    };
    issues
        .edit_issue(&repo, 1, edit("still secret", None), actor, at(2), Team)
        .await
        .unwrap();
    issues
        .set_issue_label(&repo, 1, bug.id, true, actor, at(3), Team)
        .await
        .unwrap();
    issues
        .set_issue_assignee(&repo, 1, &alice, true, actor, at(4), Team)
        .await
        .unwrap();
    let close = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&repo, 1, close, actor, at(5), Team)
        .await
        .unwrap();
    issues
        .delete_issue_comment(&repo, 1, said.id, actor, at(6), Team)
        .await
        .unwrap();
    issues
        .edit_issue(&repo, 1, edit("public", Some(Public)), actor, at(7), Team)
        .await
        .unwrap();
    let events = |viewer| issues.issue_events(&repo, 1, viewer, None, 100);
    assert_eq!(events(Outsider).await.unwrap(), []);
    assert_eq!(events(Team).await.unwrap().len(), 8);

    issues
        .edit_issue(
            &repo,
            1,
            edit("hidden again", Some(Internal)),
            actor,
            at(8),
            Team,
        )
        .await
        .unwrap();
    issues
        .edit_issue(&repo, 1, edit("back", Some(Public)), actor, at(9), Team)
        .await
        .unwrap();
    assert_eq!(events(Outsider).await.unwrap(), []);

    // A comment on an internal issue stays internal once it is published, whatever it asked for.
    let secret = issues
        .create_issue(&repo, new_issue("later", Internal))
        .await
        .unwrap();
    let said = comment(issues, secret.number, "not for all", Public, 10).await;
    assert_eq!(said.visibility, Internal);
    let publish = IssueEdit {
        visibility: Some(Public),
        ..Default::default()
    };
    issues
        .edit_issue(&repo, secret.number, publish, actor, at(11), Team)
        .await
        .unwrap();
    let seen = issues
        .list_issue_comments(&repo, secret.number, Outsider, None, 100)
        .await
        .unwrap();
    assert_eq!(seen, []);

    let body = |text: &str| IssueEdit {
        body: Some(text.into()),
        ..Default::default()
    };
    let bob = user("bob");
    for (text, who) in [("own words", &alice), ("other words", &bob)] {
        issues
            .edit_issue(&repo, secret.number, body(text), by(who), at(12), Team)
            .await
            .unwrap();
    }
    let edits: Vec<_> = issues
        .issue_events(&repo, secret.number, Team, None, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == IssueEventKind::BodyEdited)
        .map(|e| (e.actor, e.from, e.to))
        .collect();
    assert_eq!(edits, [(bob, None, None)]);

    let root = user("root");
    let session = Actor {
        acting_admin: Some(&root),
        ..by(&alice)
    };
    issues
        .edit_issue(&repo, secret.number, body("by root"), session, at(13), Team)
        .await
        .unwrap();
    let events = issues
        .issue_events(&repo, secret.number, Team, None, 100)
        .await
        .unwrap();
    let last = events.last().unwrap();
    assert_eq!(
        (last.kind, &last.actor, last.acting_admin.as_ref()),
        (IssueEventKind::BodyEdited, &alice, Some(&root))
    );
}

pub async fn an_outsider_writes_nothing_internal_and_reads_back_only_their_own_view(store: Store) {
    let issues = store.issues();
    let repo = repo();
    let eve = user("eve");
    let actor = by(&eve);
    for (title, visibility) in [("open", Public), ("secret", Internal)] {
        issues
            .create_issue(&repo, new_issue(title, visibility))
            .await
            .unwrap();
    }
    let bug = issues.create_label(&repo, label("bug")).await.unwrap();
    let under_secret = comment(issues, 2, "on a secret", Internal, 1).await;
    let hidden = comment(issues, 1, "for the team", Internal, 2).await;
    let close = IssueStateChange::Close(CloseReason::Completed);
    let retitle = IssueEdit {
        title: Some("mine".into()),
        ..Default::default()
    };
    let refused = [
        issues
            .edit_issue(&repo, 2, retitle.clone(), actor, at(3), Outsider)
            .await
            .map(drop),
        issues
            .set_issue_state(&repo, 2, close, actor, at(3), Outsider)
            .await
            .map(drop),
        issues
            .set_issue_label(&repo, 2, bug.id, true, actor, at(3), Outsider)
            .await
            .map(drop),
        issues
            .set_issue_assignee(&repo, 2, &eve, true, actor, at(3), Outsider)
            .await
            .map(drop),
        issues
            .edit_issue_comment(&repo, 2, under_secret.id, "x", at(3), Outsider)
            .await
            .map(drop),
        issues
            .delete_issue_comment(&repo, 2, under_secret.id, actor, at(3), Outsider)
            .await,
    ];
    for r in refused {
        assert!(matches!(r, Err(PynError::IssueNotFound(2))), "{r:?}");
    }
    let unseen = [
        issues
            .edit_issue_comment(&repo, 1, hidden.id, "x", at(3), Outsider)
            .await
            .map(drop),
        issues
            .delete_issue_comment(&repo, 1, hidden.id, actor, at(3), Outsider)
            .await,
    ];
    for r in unseen {
        assert!(matches!(r, Err(PynError::IssueCommentNotFound(_))), "{r:?}");
    }
    let untouched = issues.get_issue(&repo, 2, Team).await.unwrap().unwrap();
    assert_eq!(
        (
            untouched.title.as_str(),
            untouched.state,
            untouched.updated_at
        ),
        ("secret", IssueState::Open, at(0))
    );

    let hide = IssueEdit {
        visibility: Some(Internal),
        ..retitle
    };
    let seen = [
        issues
            .edit_issue(&repo, 1, hide, actor, at(4), Outsider)
            .await,
        issues
            .set_issue_state(&repo, 1, close, actor, at(5), Outsider)
            .await,
        issues
            .set_issue_label(&repo, 1, bug.id, true, actor, at(6), Outsider)
            .await,
        issues
            .set_issue_assignee(&repo, 1, &eve, true, actor, at(7), Outsider)
            .await,
    ];
    for issue in seen {
        let issue = issue.unwrap();
        assert_eq!((issue.visibility, issue.comments), (Public, 0));
    }
}

pub async fn issue_changes_are_recorded_in_the_timeline(store: Store) {
    let issues = store.issues();
    let repo = repo();
    let (alice, bob, root) = (user("alice"), user("bob"), user("root"));
    issues
        .create_issue(&repo, new_issue("old", Public))
        .await
        .unwrap();
    let bug = issues.create_label(&repo, label("bug")).await.unwrap();
    let edit = IssueEdit {
        title: Some("new".into()),
        body: Some("more".into()),
        issue_type: Some(IssueType::Bug),
        visibility: None,
    };
    let admin = Actor {
        user: &alice,
        acting_admin: Some(&root),
        agent: None,
    };
    let edited = issues
        .edit_issue(&repo, 1, edit.clone(), admin, at(1), Team)
        .await
        .unwrap();
    assert_eq!(
        (
            edited.title.as_str(),
            edited.body.as_str(),
            edited.updated_at
        ),
        ("new", "more", at(1))
    );
    let again = issues
        .edit_issue(&repo, 1, edit, by(&alice), at(2), Team)
        .await
        .unwrap();
    assert_eq!(again.updated_at, at(1));

    let close = IssueStateChange::Close(CloseReason::NotPlanned);
    let closed = issues
        .set_issue_state(&repo, 1, close, by(&bob), at(3), Team)
        .await
        .unwrap();
    assert_eq!(
        (
            closed.state,
            closed.state_reason,
            closed.closed_by,
            closed.closed_at
        ),
        (
            IssueState::Closed,
            Some(CloseReason::NotPlanned),
            Some(bob.clone()),
            Some(at(3))
        )
    );
    issues
        .set_issue_state(&repo, 1, close, by(&alice), at(4), Team)
        .await
        .unwrap();
    let open = issues
        .set_issue_state(&repo, 1, IssueStateChange::Reopen, by(&alice), at(5), Team)
        .await
        .unwrap();
    assert_eq!(
        (
            open.state,
            open.state_reason,
            open.closed_by,
            open.closed_at
        ),
        (IssueState::Open, None, None, None)
    );

    for on in [true, true] {
        let i = issues
            .set_issue_label(&repo, 1, bug.id, on, by(&alice), at(6), Team)
            .await
            .unwrap();
        assert_eq!(i.labels, std::slice::from_ref(&bug));
        let i = issues
            .set_issue_assignee(&repo, 1, &bob, on, by(&alice), at(7), Team)
            .await
            .unwrap();
        assert_eq!(i.assignees, std::slice::from_ref(&bob));
    }
    for on in [false, false] {
        issues
            .set_issue_label(&repo, 1, bug.id, on, by(&alice), at(8), Team)
            .await
            .unwrap();
        let i = issues
            .set_issue_assignee(&repo, 1, &bob, on, by(&alice), at(9), Team)
            .await
            .unwrap();
        assert!(i.assignees.is_empty() && i.labels.is_empty());
    }

    let c = comment(issues, 1, "typo", Public, 10).await;
    let fixed = issues
        .edit_issue_comment(&repo, 1, c.id, "fixed", at(11), Team)
        .await
        .unwrap();
    assert_eq!(
        (fixed.body.as_str(), fixed.edited_at),
        ("fixed", Some(at(11)))
    );
    issues
        .delete_issue_comment(&repo, 1, c.id, by(&alice), at(12), Team)
        .await
        .unwrap();
    let gone = issues
        .edit_issue_comment(&repo, 1, c.id, "x", at(13), Team)
        .await;
    assert!(matches!(gone, Err(PynError::IssueCommentNotFound(_))));
    assert_eq!(
        issues
            .get_issue_comment(&repo, 1, c.id, Team)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        issues
            .get_issue(&repo, 1, Team)
            .await
            .unwrap()
            .unwrap()
            .comments,
        0
    );

    let events = issues
        .issue_events(&repo, 1, Team, None, 100)
        .await
        .unwrap();
    use IssueEventKind::*;
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            Retitled,
            BodyEdited,
            Retyped,
            Closed,
            Reopened,
            Labeled,
            Assigned,
            Unlabeled,
            Unassigned,
            CommentDeleted
        ]
    );
    let detail = |n: usize| {
        let e = &events[n];
        (e.from.as_deref(), e.to.as_deref())
    };
    assert_eq!(detail(0), (Some("old"), Some("new")));
    assert_eq!(events[0].acting_admin, Some(root));
    assert_eq!(detail(3), (None, Some("not_planned")));
    assert_eq!(detail(7), (Some("bug"), None));
    assert_eq!(events[6].subject, Some(bob));
    let rest = issues
        .issue_events(&repo, 1, Team, Some(events[8].id), 100)
        .await
        .unwrap();
    assert_eq!(rest, events[9..]);
}

pub async fn issues_are_filtered_and_labels_are_unique(store: Store) {
    let issues = store.issues();
    let repo = repo();
    let (alice, bob) = (user("alice"), user("bob"));
    for n in 0..3 {
        let new = NewIssue {
            author: if n == 1 { bob.clone() } else { alice.clone() },
            issue_type: if n == 2 {
                IssueType::Task
            } else {
                IssueType::Issue
            },
            ..new_issue("t", Public)
        };
        issues.create_issue(&repo, new).await.unwrap();
    }
    let ui = issues.create_label(&repo, label("UI")).await.unwrap();
    let art = issues.create_label(&repo, label("art")).await.unwrap();
    let taken = issues.create_label(&repo, label("ui")).await;
    assert!(matches!(taken, Err(PynError::LabelExists(_))), "{taken:?}");
    let rename = LabelEdit {
        name: Some("Art".into()),
        ..Default::default()
    };
    let renamed = issues.edit_label(&repo, ui.id, rename.clone()).await;
    assert!(matches!(renamed, Err(PynError::LabelExists(_))));
    assert_eq!(
        issues.edit_label(&repo, art.id, rename).await.unwrap().name,
        "Art"
    );
    let names = |l: Vec<crate::issue::Label>| l.into_iter().map(|l| l.name).collect::<Vec<_>>();
    assert_eq!(
        names(issues.list_labels(&repo).await.unwrap()),
        ["Art", "UI"]
    );
    let wanted = ["ui".to_string(), "x".to_string()];
    let named = issues
        .labels_named(std::slice::from_ref(&repo), &wanted)
        .await;
    assert_eq!(named.unwrap(), ["UI"]);
    let foreign = issues
        .create_label(&RepoId::new("other"), label("x"))
        .await
        .unwrap();
    let wrong = issues
        .set_issue_label(&repo, 1, foreign.id, true, by(&alice), at(1), Team)
        .await;
    assert!(matches!(wrong, Err(PynError::LabelNotFound(_))));

    issues
        .set_issue_label(&repo, 2, ui.id, true, by(&alice), at(1), Team)
        .await
        .unwrap();
    issues
        .set_issue_assignee(&repo, 3, &bob, true, by(&alice), at(1), Team)
        .await
        .unwrap();
    issues
        .set_issue_state(
            &repo,
            1,
            IssueStateChange::Close(CloseReason::Completed),
            by(&alice),
            at(2),
            Team,
        )
        .await
        .unwrap();
    let cases: [(IssueFilter, &[u64]); 5] = [
        (
            IssueFilter {
                state: Some(IssueState::Open),
                ..Default::default()
            },
            &[3, 2],
        ),
        (
            IssueFilter {
                issue_type: Some(IssueType::Task),
                ..Default::default()
            },
            &[3],
        ),
        (
            IssueFilter {
                author: Some(alice.clone()),
                ..Default::default()
            },
            &[3, 1],
        ),
        (
            IssueFilter {
                assignee: Some(bob.clone()),
                ..Default::default()
            },
            &[3],
        ),
        (
            IssueFilter {
                label: Some(ui.id),
                ..Default::default()
            },
            &[2],
        ),
    ];
    for (filter, expected) in cases {
        assert_eq!(
            numbers(issues, filter.clone(), Team).await,
            expected,
            "{filter:?}"
        );
    }
    let page = issues
        .list_issues(&repo, &IssueFilter::default(), Team, Some(3), 1)
        .await
        .unwrap();
    assert_eq!(page.iter().map(|i| i.number).collect::<Vec<_>>(), [2]);

    issues.delete_label(&repo, ui.id).await.unwrap();
    let two = issues.get_issue(&repo, 2, Team).await.unwrap().unwrap();
    assert!(two.labels.is_empty());
    assert!(matches!(
        issues.delete_label(&repo, ui.id).await,
        Err(PynError::LabelNotFound(_))
    ));
}

pub async fn issue_people_follow_a_rename_and_outlive_their_account(meta: Store, access: Access) {
    let (alice, al) = (user("alice"), user("al"));
    let account = new_account("alice", "alice@example.org", 0);
    assert!(access.create_account(account).await.unwrap());
    let issues = meta.issues();
    let repo = repo();
    issues
        .create_issue(&repo, new_issue("t", Public))
        .await
        .unwrap();
    issues
        .set_issue_assignee(&repo, 1, &alice, true, by(&alice), at(1), Team)
        .await
        .unwrap();
    comment(issues, 1, "mine", Public, 2).await;
    let close = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&repo, 1, close, by(&alice), at(3), Team)
        .await
        .unwrap();

    let renamed = access
        .rename_account(&alice, &al, at(4), &[])
        .await
        .unwrap();
    let RenameOutcome::Renamed {
        owner_rows_moved, ..
    } = renamed
    else {
        panic!("{renamed:?}");
    };
    if !owner_rows_moved {
        meta.rename_owner(&alice, &al, at(4)).await.unwrap();
    }
    let everyone = |name: UserId| async move {
        let issue = issues
            .get_issue(&self::repo(), 1, Team)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(issue.author, name);
        assert_eq!(issue.closed_by.as_ref(), Some(&name));
        assert_eq!(issue.assignees, std::slice::from_ref(&name));
        let comments = issues
            .list_issue_comments(&self::repo(), 1, Team, None, 10)
            .await
            .unwrap();
        assert_eq!(comments[0].author, name);
        let events = issues
            .issue_events(&self::repo(), 1, Team, None, 10)
            .await
            .unwrap();
        assert_eq!(events[0].actor, name);
        assert_eq!(events[0].subject.as_ref(), Some(&name));
        let filter = IssueFilter {
            author: Some(name.clone()),
            assignee: Some(name),
            ..Default::default()
        };
        assert_eq!(numbers(issues, filter, Team).await, [1]);
    };
    everyone(al.clone()).await;

    let deletion = AccountDeletion {
        user: al.clone(),
        requested_by: al.clone(),
        by_owner: true,
        reason: None,
        scheduled_at: at(5),
        purge_at: at(6),
    };
    access
        .schedule_account_deletion_with_events(deletion, true, &[], None)
        .await
        .unwrap();
    access
        .purge_account_with_events(&al, at(7), at(100), &[], None)
        .await
        .unwrap();
    everyone(al.clone()).await;
    assert!(meta.author_appears(&al).await.unwrap());
    assert!(!meta.author_appears(&user("bob")).await.unwrap());
}

pub async fn issue_openers_and_the_caps_hold(store: Store) {
    let h = harness(store);
    let (issues, repo) = (h.store.issues(), repo());
    let alice = user("alice");
    assert_eq!(
        issues.issue_openers(&repo).await.unwrap(),
        IssueOpeners::Everyone
    );
    for openers in [IssueOpeners::Nobody, IssueOpeners::Members] {
        issues.set_issue_openers(&repo, openers).await.unwrap();
        assert_eq!(issues.issue_openers(&repo).await.unwrap(), openers);
    }
    issues
        .create_issue(&repo, new_issue("capped", Public))
        .await
        .unwrap();
    let mut ids = Vec::new();
    for n in 0..=ISSUE_LABELS_MAX {
        let made = issues.create_label(&repo, label(&format!("l{n}"))).await;
        ids.push(made.unwrap().id);
    }
    for (n, id) in ids.iter().enumerate() {
        let put = issues
            .set_issue_label(&repo, 1, *id, true, by(&alice), at(1), Team)
            .await;
        assert_eq!(put.is_ok(), n < ISSUE_LABELS_MAX, "label {n}");
    }
    for n in 0..=ISSUE_ASSIGNEES_MAX {
        let who = user(&format!("u{n}"));
        let put = issues
            .set_issue_assignee(&repo, 1, &who, true, by(&alice), at(1), Team)
            .await;
        assert_eq!(put.is_ok(), n < ISSUE_ASSIGNEES_MAX, "assignee {n}");
    }
}

/// Authorship and the author's own close follow the account, not the name.
pub async fn issue_authorship_follows_the_account(meta: Store, access: Access) {
    let (alice, bob) = (user("alice"), user("bob"));
    for name in ["alice", "bob"] {
        let account = new_account(name, &format!("{name}@example.org"), 0);
        assert!(access.create_account(account).await.unwrap());
    }
    let repo = repo();
    let issues = meta.issues();
    issues
        .create_issue(&repo, new_issue("mine", Public))
        .await
        .unwrap();
    let written = comment(issues, 1, "hello", Public, 1).await.id;
    for (who, id, want) in [
        (&alice, None, true),
        (&bob, None, false),
        (&alice, Some(written), true),
        (&bob, Some(written), false),
    ] {
        let found = issues.is_issue_author(&repo, 1, id, who).await.unwrap();
        assert_eq!(found, want, "{who} {id:?}");
    }
    let own = IssueStateChange::CloseOwn(CloseReason::Completed);
    let set = |change, who| issues.set_issue_state(&repo, 1, change, who, at(2), Team);
    set(own, by(&alice)).await.unwrap();
    set(IssueStateChange::ReopenOwn, by(&alice)).await.unwrap();
    let close = IssueStateChange::Close(CloseReason::Completed);
    set(close, by(&bob)).await.unwrap();
    for change in [IssueStateChange::ReopenOwn, own] {
        let refused = set(change, by(&alice)).await;
        assert!(matches!(refused, Err(PynError::Forbidden(_))), "{change:?}");
    }
}

fn milestone(title: &str, due: Option<u32>) -> NewMilestone {
    NewMilestone {
        title: title.into(),
        description: String::new(),
        due_on: due.and_then(|day| chrono::NaiveDate::from_ymd_opt(2027, 1, day)),
        now: at(0),
    }
}

fn in_repo(number: u64) -> Option<(MilestoneScope, u64)> {
    Some((MilestoneScope::Repository, number))
}

pub async fn milestones_number_apart_and_keep_titles_unique(store: Store) {
    let issues = store.issues();
    let repo = repo();
    issues
        .create_issue(&repo, new_issue("t", Public))
        .await
        .unwrap();
    let mut made = Vec::new();
    for (title, due) in [("undated", None), ("later", Some(20)), ("Soon", Some(3))] {
        made.push(
            issues
                .create_milestone(&own(), milestone(title, due), by(&user("alice")))
                .await
                .unwrap(),
        );
    }
    assert_eq!(made.iter().map(|m| m.number).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!((made[0].state, made[0].open_issues), (IssueState::Open, 0));
    let taken = issues
        .create_milestone(&own(), milestone("soon", None), by(&user("alice")))
        .await;
    assert!(
        matches!(taken, Err(PynError::MilestoneExists(_))),
        "{taken:?}"
    );
    let rename = |title: &str| MilestoneEdit {
        title: Some(title.into()),
        ..Default::default()
    };
    let taken = issues
        .edit_milestone(
            &own(),
            1,
            rename("LATER"),
            by(&user("alice")),
            at(1),
            &readers(Team),
        )
        .await;
    assert!(matches!(taken, Err(PynError::MilestoneExists(_))));

    let same = issues
        .edit_milestone(
            &own(),
            3,
            rename("Soon"),
            by(&user("alice")),
            at(1),
            &readers(Team),
        )
        .await
        .unwrap()
        .1;
    assert_eq!(same.updated_at, at(0));
    let close = MilestoneEdit {
        state: Some(IssueState::Closed),
        due_on: Some(None),
        description: Some("done".into()),
        ..Default::default()
    };
    let (before, closed) = issues
        .edit_milestone(&own(), 3, close, by(&user("alice")), at(2), &readers(Team))
        .await
        .unwrap();
    assert_eq!(before.state, IssueState::Open);
    assert_eq!(
        (closed.state, closed.closed_at, closed.updated_at),
        (IssueState::Closed, Some(at(2)), at(2))
    );
    assert_eq!((closed.due_on, closed.description.as_str()), (None, "done"));
    let listed = |state| async move {
        let found = issues
            .list_milestones(&own(), state, &readers(Team), false, None, 100)
            .await;
        let found = found.unwrap();
        found.iter().map(|m| m.number).collect::<Vec<_>>()
    };
    assert_eq!(listed(None).await, [2, 1, 3]);
    assert_eq!(listed(Some(IssueState::Open)).await, [2, 1]);
    assert_eq!(listed(Some(IssueState::Closed)).await, [3]);
    // Past a dated cursor come the later dates and the undated; past an undated one only higher numbers.
    let all = issues
        .list_milestones(&own(), None, &readers(Team), false, None, 100)
        .await;
    let all = all.unwrap();
    for (at_row, rest) in [(0, vec![1, 3]), (1, vec![3]), (2, vec![])] {
        let after = Some(all[at_row].cursor());
        let found = issues
            .list_milestones(&own(), None, &readers(Team), false, after, 100)
            .await;
        let found: Vec<_> = found.unwrap().iter().map(|m| m.number).collect();
        assert_eq!(found, rest, "after row {at_row}");
    }
    let first = issues
        .list_milestones(&own(), None, &readers(Team), false, None, 2)
        .await;
    assert_eq!(first.unwrap(), all[..2]);
    let open = Some(IssueState::Open);
    assert_eq!(
        issues
            .count_milestones(&own(), None, &readers(Team), false)
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        issues
            .count_milestones(&own(), open, &readers(Team), false)
            .await
            .unwrap(),
        2
    );
    let reopen = MilestoneEdit {
        state: Some(IssueState::Open),
        ..Default::default()
    };
    let open = issues
        .edit_milestone(&own(), 3, reopen, by(&user("alice")), at(3), &readers(Team))
        .await
        .unwrap()
        .1;
    assert_eq!((open.state, open.closed_at), (IssueState::Open, None));

    issues
        .delete_milestone(&own(), 3, by(&user("alice")), at(4))
        .await
        .unwrap();
    let gone = issues.get_milestone(&own(), 3, &readers(Team)).await;
    assert!(matches!(gone, Err(PynError::MilestoneNotFound(3))));
    assert!(matches!(
        issues
            .delete_milestone(&own(), 3, by(&user("alice")), at(4))
            .await,
        Err(PynError::MilestoneNotFound(3))
    ));
    let next = issues
        .create_milestone(&own(), milestone("Soon", None), by(&user("alice")))
        .await;
    assert_eq!(next.unwrap().number, 4);
    let elsewhere = issues
        .create_milestone(
            &MilestoneOwner::Repository(RepoId::new("other")),
            milestone("undated", None),
            by(&user("alice")),
        )
        .await
        .unwrap();
    assert_eq!(elsewhere.number, 1);
}

pub async fn milestone_counts_and_filters_hide_internal_issues(store: Store) {
    let issues = store.issues();
    let repo = repo();
    let alice = user("alice");
    let m = issues
        .create_milestone(&own(), milestone("v1", None), by(&alice))
        .await
        .unwrap()
        .number;
    for (title, visibility) in [
        ("open", Public),
        ("shut", Public),
        ("secret", Internal),
        ("secret shut", Internal),
        ("loose", Public),
    ] {
        issues
            .create_issue(&repo, new_issue(title, visibility))
            .await
            .unwrap();
    }
    for number in 1..=4 {
        issues
            .set_issue_milestone(&repo, None, number, in_repo(m), by(&alice), at(1), Team)
            .await
            .unwrap();
    }
    let close = IssueStateChange::Close(CloseReason::Completed);
    for number in [2, 4] {
        issues
            .set_issue_state(&repo, number, close, by(&alice), at(2), Team)
            .await
            .unwrap();
    }
    for (viewer, counts) in [(Team, (2, 2)), (Outsider, (1, 1))] {
        let one = issues
            .get_milestone(&own(), m, &readers(viewer))
            .await
            .unwrap();
        assert_eq!((one.open_issues, one.closed_issues), counts, "{viewer:?}");
        assert_eq!(one.updated_at, at(0));
        let listed = issues
            .list_milestones(&own(), None, &readers(viewer), false, None, 100)
            .await
            .unwrap();
        assert_eq!(listed, std::slice::from_ref(&one));
    }
    let filtered = |milestone, viewer| {
        let filter = IssueFilter {
            milestone: Some(milestone),
            ..Default::default()
        };
        numbers(issues, filter, viewer)
    };
    use MilestoneFilter::{Any, None as No, Number};
    use MilestoneScope::{Organization, Repository};
    assert_eq!(filtered(Number(Repository, m), Team).await, [4, 3, 2, 1]);
    assert_eq!(filtered(Number(Repository, m), Outsider).await, [2, 1]);
    assert_eq!(filtered(Any, Outsider).await, [2, 1]);
    assert_eq!(filtered(No, Team).await, [5]);
    assert!(filtered(Number(Repository, 99), Team).await.is_empty());
    assert!(filtered(Number(Repository, 0), Team).await.is_empty());
    assert!(filtered(Number(Organization, m), Team).await.is_empty());

    let hidden = issues
        .set_issue_milestone(&repo, None, 3, in_repo(m), by(&alice), at(3), Outsider)
        .await;
    assert!(matches!(hidden, Err(PynError::IssueNotFound(3))));
}

pub async fn an_issue_is_in_one_milestone_and_deleting_it_keeps_the_issue(store: Store) {
    let issues = store.issues();
    let repo = repo();
    let alice = user("alice");
    issues
        .create_issue(&repo, new_issue("t", Public))
        .await
        .unwrap();
    for title in ["v1", "v2"] {
        issues
            .create_milestone(&own(), milestone(title, None), by(&alice))
            .await
            .unwrap();
    }
    let put = |milestone: Option<u64>, minute| {
        let milestone = milestone.and_then(in_repo);
        issues.set_issue_milestone(&repo, None, 1, milestone, by(&alice), at(minute), Team)
    };
    let held = put(Some(1), 1).await.unwrap();
    assert_eq!(
        held.milestone.map(|m| (m.number, m.title)),
        Some((1, "v1".into()))
    );
    assert_eq!(put(Some(1), 2).await.unwrap().updated_at, at(1));
    assert_eq!(
        put(Some(2), 3).await.unwrap().milestone.map(|m| m.number),
        Some(2)
    );
    let out = put(Option::None, 4).await.unwrap();
    assert_eq!((out.milestone, out.updated_at), (Option::None, at(4)));
    let missing = put(Some(9), 5).await;
    assert!(matches!(missing, Err(PynError::MilestoneNotFound(9))));

    let events = issues
        .issue_events(&repo, 1, Team, Option::None, 100)
        .await
        .unwrap();
    use IssueEventKind::{Demilestoned, Milestoned};
    let seen: Vec<_> = events
        .iter()
        .map(|e| (e.kind, e.from.as_deref(), e.to.as_deref()))
        .collect();
    assert_eq!(
        seen,
        [
            (Milestoned, Option::None, Some("v1")),
            (Demilestoned, Some("v1"), Option::None),
            (Milestoned, Option::None, Some("v2")),
            (Demilestoned, Some("v2"), Option::None),
        ]
    );

    put(Some(2), 6).await.unwrap();
    issues
        .delete_milestone(&own(), 2, by(&alice), at(7))
        .await
        .unwrap();
    let kept = issues.get_issue(&repo, 1, Team).await.unwrap().unwrap();
    assert_eq!((kept.milestone, kept.updated_at), (Option::None, at(7)));
    let events = issues
        .issue_events(&repo, 1, Team, Option::None, 100)
        .await
        .unwrap();
    let last = events.last().unwrap();
    assert_eq!(
        (last.kind, last.from.as_deref(), last.at),
        (Demilestoned, Some("v2"), at(7))
    );
}

fn day(n: u32) -> chrono::DateTime<chrono::Utc> {
    at(0) + chrono::Duration::days(n.into())
}

/// A milestone as it stood at the end of a day, read from events alone.
#[derive(Debug, PartialEq)]
struct Past {
    title: String,
    due_on: Option<chrono::NaiveDate>,
    members: Vec<u64>,
    open: usize,
}

async fn rebuilt(
    issues: &dyn IssueStore,
    id: u64,
    until: chrono::DateTime<chrono::Utc>,
) -> Option<Past> {
    let history = issues.milestone_events(&own(), Option::None, 100).await;
    let last: MilestoneEvent = history
        .unwrap()
        .into_iter()
        .rfind(|e| e.milestone.id == id && e.at <= until)?;
    if last.kind == MilestoneEventKind::Deleted {
        return Option::None;
    }
    let mut past = Past {
        title: last.title,
        due_on: last.due_on,
        members: Vec::new(),
        open: 0,
    };
    for number in 1..=3 {
        let events = issues
            .issue_events(&repo(), number, Team, Option::None, 100)
            .await;
        let (mut member, mut open) = (false, true);
        for e in events.unwrap().iter().filter(|e| e.at <= until) {
            let named = e.milestone.is_some_and(|m| m.id == id);
            match e.kind {
                IssueEventKind::Milestoned if named => member = true,
                IssueEventKind::Demilestoned if named => member = false,
                IssueEventKind::Closed => open = false,
                IssueEventKind::Reopened => open = true,
                _ => {}
            }
        }
        if member {
            past.members.push(number);
            past.open += usize::from(open);
        }
    }
    Some(past)
}

pub async fn a_milestones_past_is_rebuilt_from_the_events(store: Store) {
    let issues = store.issues();
    let repo = repo();
    let alice = user("alice");
    let date = |d| chrono::NaiveDate::from_ymd_opt(2027, 3, d);
    for title in ["a", "b", "c"] {
        issues
            .create_issue(&repo, new_issue(title, Public))
            .await
            .unwrap();
    }
    let new = NewMilestone {
        title: "v1".into(),
        description: "first".into(),
        due_on: date(1),
        now: day(1),
    };
    let made = issues
        .create_milestone(&own(), new, by(&alice))
        .await
        .unwrap();
    let put = |number, milestone: Option<u64>, n| {
        let milestone = milestone.and_then(in_repo);
        issues.set_issue_milestone(&repo, None, number, milestone, by(&alice), day(n), Team)
    };
    put(1, Some(1), 2).await.unwrap();
    put(2, Some(1), 2).await.unwrap();
    let close = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&repo, 1, close, by(&alice), day(3), Team)
        .await
        .unwrap();
    let edit = MilestoneEdit {
        title: Some("v1.0".into()),
        due_on: Some(date(15)),
        ..Default::default()
    };
    issues
        .edit_milestone(&own(), 1, edit, by(&alice), day(4), &readers(Team))
        .await
        .unwrap();
    put(3, Some(1), 4).await.unwrap();
    put(2, Option::None, 5).await.unwrap();
    issues
        .set_issue_state(&repo, 1, IssueStateChange::Reopen, by(&alice), day(6), Team)
        .await
        .unwrap();
    for (state, n) in [(IssueState::Closed, 7), (IssueState::Open, 8)] {
        let edit = MilestoneEdit {
            state: Some(state),
            ..Default::default()
        };
        issues
            .edit_milestone(&own(), 1, edit, by(&alice), day(n), &readers(Team))
            .await
            .unwrap();
    }
    issues
        .delete_milestone(&own(), 1, by(&alice), day(9))
        .await
        .unwrap();
    // The title is free again, for a milestone with its own id.
    let next = issues
        .create_milestone(&own(), milestone("v1.0", Option::None), by(&alice))
        .await
        .unwrap();
    assert_ne!(next.id, made.id);

    let past = |title: &str, due, members: &[u64], open| Past {
        title: title.into(),
        due_on: date(due),
        members: members.to_vec(),
        open,
    };
    for (n, expected) in [
        (1, past("v1", 1, &[], 0)),
        (2, past("v1", 1, &[1, 2], 2)),
        (3, past("v1", 1, &[1, 2], 1)),
        (4, past("v1.0", 15, &[1, 2, 3], 2)),
        (5, past("v1.0", 15, &[1, 3], 1)),
        (6, past("v1.0", 15, &[1, 3], 2)),
    ] {
        assert_eq!(
            rebuilt(issues, made.id, day(n)).await,
            Some(expected),
            "day {n}"
        );
    }
    assert_eq!(rebuilt(issues, made.id, day(9)).await, Option::None);

    let history = issues.milestone_events(&own(), Option::None, 100).await;
    let seen: Vec<_> = history
        .unwrap()
        .into_iter()
        .filter(|e| e.milestone.id == made.id)
        .map(|e| {
            assert_eq!((e.actor, e.number), (alice.clone(), 1), "{:?}", e.kind);
            (e.kind, e.from, e.to)
        })
        .collect();
    use MilestoneEventKind::*;
    let text = |s: &str| Some(s.to_string());
    assert_eq!(
        seen,
        [
            (Created, Option::None, text("first")),
            (Retitled, text("v1"), text("v1.0")),
            (DueChanged, text("2027-03-01"), text("2027-03-15")),
            (Closed, text("open"), text("closed")),
            (Reopened, text("closed"), text("open")),
            (Deleted, text("first"), Option::None),
        ]
    );
    // Each membership event keeps the title of its day.
    let events = issues.issue_events(&repo, 1, Team, Option::None, 100).await;
    let titled: Vec<_> = events
        .unwrap()
        .into_iter()
        .filter(|e| e.milestone.is_some())
        .map(|e| (e.from, e.to))
        .collect();
    assert_eq!(
        titled,
        [(Option::None, text("v1")), (text("v1.0"), Option::None)]
    );
}

fn search(q: &str) -> IssueFilter {
    IssueFilter {
        search: SearchQuery::parse(q).unwrap(),
        ..Default::default()
    }
}

async fn text_issue(
    issues: &dyn IssueStore,
    title: &str,
    body: &str,
    visibility: IssueVisibility,
) -> u64 {
    let mut new = new_issue(title, visibility);
    new.body = body.into();
    issues.create_issue(&repo(), new).await.unwrap().number
}

pub async fn an_issue_search_reads_titles_bodies_and_comments_best_first(store: Store) {
    let h = harness(store);
    let issues = h.store.issues();
    text_issue(issues, "Crash on start", "seen in src/main.rs", Public).await;
    text_issue(issues, "Slow sync", "it can crash on large files", Public).await;
    text_issue(issues, "Docs", "nothing here", Public).await;
    comment(issues, 3, "a Crash, on-start too", Public, 1).await;
    text_issue(issues, "Crashes", "snake_case Überraschung", Public).await;

    for (q, expected) in [
        // Title before body before comment, then newest.
        ("crash", &[1, 2, 3][..]),
        ("CRASH start", &[1, 3]),
        ("\"on start\"", &[1, 3]),
        ("\"start on\"", &[]),
        ("main.rs", &[1]),
        ("case überraschung", &[4]),
        ("crash -start", &[2]),
        ("sync or docs", &[3, 2]),
        ("docs crash", &[3]),
        ("-crash", &[4]),
        ("??", &[]),
    ] {
        assert_eq!(numbers(issues, search(q), Team).await, expected, "{q}");
    }

    let mut filter = search("crash");
    let mut pages = Vec::new();
    let mut before = None;
    loop {
        let page = issues
            .list_issues(&repo(), &filter, Team, before, 1)
            .await
            .unwrap();
        let Some(last) = page.last() else { break };
        before = Some(last.number);
        pages.push(last.number);
    }
    assert_eq!(pages, [1, 2, 3]);

    filter.state = Some(IssueState::Closed);
    assert!(numbers(issues, filter.clone(), Team).await.is_empty());
    issues
        .set_issue_state(
            &repo(),
            2,
            IssueStateChange::Close(CloseReason::Completed),
            by(&user("alice")),
            at(2),
            Team,
        )
        .await
        .unwrap();
    assert_eq!(numbers(issues, filter, Team).await, [2]);
}

pub async fn an_issue_search_finds_nothing_the_viewer_cannot_read(store: Store) {
    let h = harness(store);
    let issues = h.store.issues();
    text_issue(issues, "secret plan", "walrus", Internal).await;
    text_issue(issues, "Public", "text", Public).await;
    let hidden = comment(issues, 2, "walrus inside", Internal, 1).await;

    for q in ["walrus", "secret", "inside or plan"] {
        assert!(numbers(issues, search(q), Outsider).await.is_empty(), "{q}");
    }
    assert_eq!(numbers(issues, search("walrus"), Team).await, [1, 2]);
    // An exclusion reads only what the viewer can.
    assert_eq!(numbers(issues, search("-walrus"), Outsider).await, [2]);
    let past_hidden = issues
        .list_issues(&repo(), &search("text"), Outsider, Some(1), 10)
        .await
        .unwrap();
    assert!(past_hidden.is_empty());

    issues
        .delete_issue_comment(&repo(), 2, hidden.id, by(&user("alice")), at(2), Team)
        .await
        .unwrap();
    assert_eq!(numbers(issues, search("walrus"), Team).await, [1]);
}

/// Alice's assigned issues across two repositories: team sight in `game`, an outsider's in `other`.
pub async fn assigned_issues_are_listed_across_repositories(meta: Store, access: Access) {
    for (at, name) in ["alice", "bob"].iter().enumerate() {
        let account = new_account(name, &format!("{name}@example.org"), at as i64);
        assert!(access.create_account(account).await.unwrap());
    }
    let (alice, bob) = (user("alice"), user("bob"));
    let issues = meta.issues();
    let (game, other) = (repo(), RepoId::new("other"));
    for (repo, visibility, minute, assignee) in [
        (&game, Public, 1, &alice),
        (&game, Internal, 2, &alice),
        (&other, Public, 2, &alice),
        (&other, Internal, 3, &alice),
        (&other, Public, 4, &bob),
    ] {
        let new = NewIssue {
            now: at(minute),
            labels: Vec::new(),
            assignees: Vec::new(),
            ..new_issue("t", visibility)
        };
        let number = issues.create_issue(repo, new).await.unwrap().number;
        issues
            .set_issue_assignee(repo, number, assignee, true, by(&alice), at(5), Team)
            .await
            .unwrap();
    }
    let mut held = issues.assigned_issue_repos(&alice).await.unwrap();
    held.sort();
    assert_eq!(held, [game.clone(), other.clone()]);

    let repos = IssueRepos {
        team: vec![game.clone()],
        outsider: vec![other.clone()],
    };
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = issues
            .list_assigned_issues(&alice, &repos, None, after.as_ref(), 1)
            .await
            .unwrap();
        let Some((repo, issue)) = page.into_iter().next() else {
            break;
        };
        after = Some(ItemCursor {
            at: issue.created_at,
            repo: repo.clone(),
            number: issue.number,
        });
        assert_eq!(issue.assignees, std::slice::from_ref(&alice));
        seen.push((repo, issue.number));
    }
    let expected = [(game.clone(), 2), (other.clone(), 1), (game.clone(), 1)];
    assert_eq!(seen, expected);
    let count = |state| issues.count_assigned_issues(&alice, &repos, state);
    assert_eq!(count(None).await.unwrap(), 3);
    assert_eq!(count(Some(IssueState::Closed)).await.unwrap(), 0);
    let close = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&game, 1, close, by(&alice), at(6), Team)
        .await
        .unwrap();
    assert_eq!(count(Some(IssueState::Closed)).await.unwrap(), 1);
    assert_eq!(count(Some(IssueState::Open)).await.unwrap(), 2);
    let none = IssueRepos::default();
    assert_eq!(
        issues
            .count_assigned_issues(&alice, &none, None)
            .await
            .unwrap(),
        0
    );
}

pub async fn losing_a_role_unassigns_open_issues(meta: Store, access_store: Access) {
    let access = AccessService::new(
        access_store.clone(),
        Arc::new(ManualClock::new(at(10))),
        Arc::new(crate::MemoryLimitEvents::new()),
    )
    .with_registry(meta.clone());
    let audit = Arc::new(MemoryAuditStore::new());
    let access = access.with_audit(audit.clone());
    let (alice, acme) = (user("alice"), user("acme"));
    let (bob, carol, dave) = (user("bob"), user("carol"), user("dave"));
    for (at, name) in ["alice", "bob", "carol", "dave"].iter().enumerate() {
        let account = new_account(name, &format!("{name}@example.org"), at as i64);
        assert!(access_store.create_account(account).await.unwrap());
    }
    let owner = session("alice");
    access.create_org(&owner, "acme").await.unwrap();
    for member in [&bob, &carol, &dave] {
        access_store
            .add_org_member(&acme, member, OrgRole::Member)
            .await
            .unwrap();
    }
    let game = RepoId::new("acme/game");
    meta.create_repo(repo_record("acme/game", "acme", "game"))
        .await
        .unwrap();
    let admin = access.principal(&game, &alice).await.unwrap();

    let issues = meta.issues();
    for title in ["open", "closed"] {
        let new = new_issue(title, Public);
        issues.create_issue(&game, new).await.unwrap();
    }
    let close = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&game, 2, close, by(&alice), at(1), Team)
        .await
        .unwrap();
    let (game_id, by_alice) = (&game, &alice);
    let assign = |who: UserId| async move {
        for number in [1, 2] {
            issues
                .set_issue_assignee(game_id, number, &who, true, by(by_alice), at(2), Team)
                .await
                .unwrap();
        }
    };
    let held = |number| async move {
        let issue = issues.get_issue(game_id, number, Team).await;
        issue.unwrap().unwrap().assignees
    };
    let none: [UserId; 0] = [];

    // Direct and team: one path going leaves the other.
    access
        .create_team(&owner, &acme, "art", None, None)
        .await
        .unwrap();
    access
        .add_team_member(&owner, &acme, "art", &bob)
        .await
        .unwrap();
    access
        .set_team_access(&admin, &game, "art", Role::Writer)
        .await
        .unwrap();
    access
        .set_user_role(&admin, &game, &bob, Role::Reader)
        .await
        .unwrap();
    assign(bob.clone()).await;
    access.remove_user_role(&admin, &game, &bob).await.unwrap();
    assert_eq!(held(1).await, std::slice::from_ref(&bob));
    access
        .remove_team_member(&owner, &acme, "art", &bob)
        .await
        .unwrap();
    assert_eq!(held(1).await, none);
    assert_eq!(held(2).await, std::slice::from_ref(&bob));
    let events = issues.issue_events(&game, 1, Team, None, 10).await.unwrap();
    let last = events.last().unwrap();
    assert_eq!(last.kind, IssueEventKind::Unassigned);
    assert_eq!((&last.actor, last.subject.as_ref()), (&alice, Some(&bob)));

    // The team's grant, then the team itself.
    access
        .add_team_member(&owner, &acme, "art", &carol)
        .await
        .unwrap();
    assign(carol.clone()).await;
    access
        .remove_team_access(&admin, &game, "art")
        .await
        .unwrap();
    assert_eq!(held(1).await, none);
    access
        .set_team_access(&admin, &game, "art", Role::Writer)
        .await
        .unwrap();
    assign(carol.clone()).await;
    access.delete_team(&owner, &acme, "art").await.unwrap();
    assert_eq!(held(1).await, none);

    // The base role: lowering it keeps a role.
    access
        .set_base_role(&admin, &game, Some(Role::Writer))
        .await
        .unwrap();
    assign(dave.clone()).await;
    access
        .set_base_role(&admin, &game, Some(Role::Reader))
        .await
        .unwrap();
    assert_eq!(held(1).await, std::slice::from_ref(&dave));
    access.set_base_role(&admin, &game, None).await.unwrap();
    assert_eq!(held(1).await, none);

    access
        .set_org_member_role(&owner, &acme, &dave, OrgRole::Owner)
        .await
        .unwrap();
    assign(dave.clone()).await;
    access
        .set_org_member_role(&owner, &acme, &dave, OrgRole::Member)
        .await
        .unwrap();
    assert_eq!(held(1).await, none);

    access
        .set_user_role(&admin, &game, &bob, Role::Writer)
        .await
        .unwrap();
    assign(bob.clone()).await;
    access.remove_org_member(&owner, &acme, &bob).await.unwrap();
    assert_eq!(held(1).await, none);

    // A role with no permissions counts as none, however the account comes to hold it.
    access_store
        .add_org_member(&acme, &bob, OrgRole::Member)
        .await
        .unwrap();
    let writing = access_store.role_definitions(&game).await.unwrap();
    let writing = writing.get(Role::Writer).clone();
    let empty = std::collections::BTreeSet::new();
    let set = |permissions| access.set_role_permissions(&admin, &game, Role::Writer, permissions);

    access
        .set_user_role(&admin, &game, &bob, Role::Writer)
        .await
        .unwrap();
    assign(bob.clone()).await;
    set(empty.clone()).await.unwrap();
    assert_eq!(held(1).await, none);
    assert!(held(2).await.contains(&bob));

    access
        .set_user_role(&admin, &game, &bob, Role::Reader)
        .await
        .unwrap();
    assign(bob.clone()).await;
    access
        .set_user_role(&admin, &game, &bob, Role::Writer)
        .await
        .unwrap();
    assert_eq!(held(1).await, none);
    access.remove_user_role(&admin, &game, &bob).await.unwrap();

    access
        .create_team(&owner, &acme, "art", None, None)
        .await
        .unwrap();
    access
        .set_team_access(&admin, &game, "art", Role::Reader)
        .await
        .unwrap();
    access
        .add_team_member(&owner, &acme, "art", &bob)
        .await
        .unwrap();
    assign(bob.clone()).await;
    access
        .set_team_access(&admin, &game, "art", Role::Writer)
        .await
        .unwrap();
    assert_eq!(held(1).await, none);

    // An emptied role from a team outranks the direct one.
    access
        .remove_team_member(&owner, &acme, "art", &bob)
        .await
        .unwrap();
    access
        .set_user_role(&admin, &game, &bob, Role::Reader)
        .await
        .unwrap();
    assign(bob.clone()).await;
    access
        .add_team_member(&owner, &acme, "art", &bob)
        .await
        .unwrap();
    assert_eq!(held(1).await, none);
    access.delete_team(&owner, &acme, "art").await.unwrap();

    assign(bob.clone()).await;
    access
        .set_base_role(&admin, &game, Some(Role::Writer))
        .await
        .unwrap();
    assert_eq!(held(1).await, none);
    access.set_base_role(&admin, &game, None).await.unwrap();
    set(writing).await.unwrap();

    // Closed meanwhile: the write leaves the assignee.
    let taken = issues
        .unassign_open_issue(&game, 2, &bob, by(&alice), at(3))
        .await
        .unwrap();
    assert!(!taken);
    assert!(held(2).await.contains(&bob));

    // Reopening takes off whoever lost the role while it was closed, and keeps the rest.
    access.remove_user_role(&admin, &game, &bob).await.unwrap();
    assert!(held(2).await.contains(&bob));
    access
        .set_user_role(&admin, &game, &carol, Role::Writer)
        .await
        .unwrap();
    assign(carol.clone()).await;
    let removals = || async {
        let query = AuditQuery {
            limit: 500,
            ..AuditQuery::default()
        };
        let events = audit.list(&AuditScope::Repo(game.clone()), &query).await;
        let events = events.unwrap().into_iter();
        events
            .filter(|e| e.action == AuditAction::IssueAssigneeRemoved)
            .map(|e| (e.actor, e.detail))
            .collect::<Vec<_>>()
    };
    assert_eq!(removals().await, []);
    // Still closed, so nothing is taken off and nothing audited.
    let gone = access
        .unassign_reopened(&game, 2, std::slice::from_ref(&bob), by(&alice))
        .await;
    assert_eq!(gone, none);
    assert_eq!(removals().await, []);
    let harness = super::harness_on(
        meta.clone(),
        Arc::new(MemoryObjectStore::new()),
        game.clone(),
        super::RULES,
    );
    let caller = access
        .issue_caller(&game, &acme, Some(&owner), admin.clone())
        .await
        .unwrap();
    let reopened = harness
        .svc
        .set_issue_state(&caller, 2, None, &access)
        .await
        .unwrap();
    assert_eq!(reopened.assignees, std::slice::from_ref(&carol));
    assert_eq!(held(2).await, std::slice::from_ref(&carol));
    let events = issues
        .issue_events(&game, 2, Team, None, 100)
        .await
        .unwrap();
    let mut taken: Vec<_> = events
        .iter()
        .rev()
        .take(2)
        .map(|e| {
            assert_eq!((e.kind, &e.actor), (IssueEventKind::Unassigned, &alice));
            e.subject.clone().unwrap()
        })
        .collect();
    taken.sort();
    assert_eq!(taken, [bob.clone(), dave.clone()]);
    let mut audited = removals().await;
    audited.sort_by(|a, b| a.1.cmp(&b.1));
    let detail = |who| format!("{who} removed from reopened issue #2: no role");
    assert_eq!(
        audited,
        [
            (alice.clone(), detail("bob")),
            (alice.clone(), detail("dave"))
        ]
    );
    let close = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&game, 2, close, by(&alice), at(3), Team)
        .await
        .unwrap();

    // A purged account keeps only what was closed.
    access
        .set_user_role(&admin, &game, &carol, Role::Writer)
        .await
        .unwrap();
    assign(carol.clone()).await;
    let deletion = AccountDeletion {
        user: carol.clone(),
        requested_by: carol.clone(),
        by_owner: true,
        reason: None,
        scheduled_at: at(3),
        purge_at: at(4),
    };
    access_store
        .schedule_account_deletion_with_events(deletion, true, &[], None)
        .await
        .unwrap();
    access.run_deletion_sweep().await.unwrap();
    assert_eq!(held(1).await, none);
    assert!(held(2).await.contains(&carol));
}

pub async fn teams_are_assigned_to_issues(meta: Store, access_store: Access) {
    let access = AccessService::new(
        access_store.clone(),
        Arc::new(ManualClock::new(at(10))),
        Arc::new(crate::MemoryLimitEvents::new()),
    )
    .with_registry(meta.clone());
    let audit = Arc::new(MemoryAuditStore::new());
    let access = access.with_audit(audit.clone());
    let (alice, acme, bob) = (user("alice"), user("acme"), user("bob"));
    for (at, name) in ["alice", "bob"].iter().enumerate() {
        let account = new_account(name, &format!("{name}@example.org"), at as i64);
        assert!(access_store.create_account(account).await.unwrap());
    }
    let owner = session("alice");
    access.create_org(&owner, "acme").await.unwrap();
    access_store
        .add_org_member(&acme, &bob, OrgRole::Member)
        .await
        .unwrap();
    let game = RepoId::new("acme/game");
    meta.create_repo(repo_record("acme/game", "acme", "game"))
        .await
        .unwrap();
    let admin = access.principal(&game, &alice).await.unwrap();
    for team in ["art", "ops"] {
        access
            .create_team(&owner, &acme, team, None, None)
            .await
            .unwrap();
        access
            .add_team_member(&owner, &acme, team, &bob)
            .await
            .unwrap();
    }
    let grant = || access.set_team_access(&admin, &game, "art", Role::Writer);
    grant().await.unwrap();
    let harness = super::harness_on(
        meta.clone(),
        Arc::new(MemoryObjectStore::new()),
        game.clone(),
        super::RULES,
    );
    let caller = access
        .issue_caller(&game, &acme, Some(&owner), admin.clone())
        .await
        .unwrap();
    let svc = &harness.svc;
    let issues = meta.issues();
    for title in ["open", "closed"] {
        let new = new_issue(title, Public);
        issues.create_issue(&game, new).await.unwrap();
    }
    let slugs = |issue: crate::issue::Issue| {
        issue
            .team_assignees
            .into_iter()
            .map(|t| t.slug)
            .collect::<Vec<_>>()
    };
    let held = |number| {
        let game = &game;
        async move {
            let issue = issues.get_issue(game, number, Team).await;
            slugs(issue.unwrap().unwrap())
        }
    };
    let assign = || async {
        for number in [1, 2] {
            let set = svc.set_issue_team(&caller, number, "art", true, &access);
            assert_eq!(slugs(set.await.unwrap()), ["art"]);
        }
    };
    let close = || async {
        let close = IssueStateChange::Close(CloseReason::Completed);
        let set = issues.set_issue_state(&game, 2, close, by(&alice), at(3), Team);
        set.await.unwrap();
    };
    let none: [String; 0] = [];

    // No access and no such team answer alike.
    for slug in ["ops", "nobody"] {
        let refused = svc.set_issue_team(&caller, 1, slug, true, &access).await;
        assert_eq!(
            refused.unwrap_err().to_string(),
            PynError::InvalidRequest(format!("the team {slug} has no access here")).to_string()
        );
    }
    let touched = || async {
        let issue = issues.get_issue(&game, 1, Team).await;
        issue.unwrap().unwrap().updated_at
    };
    let before = touched().await;
    assign().await;
    // A hidden change must not show in `updated_at`.
    assert_eq!(touched().await, before);
    assign().await;
    close().await;
    let public = issues.get_issue(&game, 1, Outsider).await.unwrap().unwrap();
    assert_eq!(slugs(public), none);
    let events = |viewer| issues.issue_events(&game, 1, viewer, None, 10);
    assert!(events(Outsider).await.unwrap().is_empty());
    let recorded = events(Team).await.unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].kind, IssueEventKind::TeamAssigned);
    assert_eq!(recorded[0].to.as_deref(), Some("art"));

    access
        .update_team(&owner, &acme, "art", Some("Artists"), None)
        .await
        .unwrap();
    let issue = issues.get_issue(&game, 1, Team).await.unwrap().unwrap();
    assert_eq!(issue.team_assignees[0].name, "Artists");

    // The team's own list, apart from the direct one.
    let team = issue.team_assignees[0].id.clone();
    let repos = IssueRepos::one(&game, Team);
    let teams = std::slice::from_ref(&team);
    let listed = || async {
        let found = issues
            .list_team_assigned_issues(&bob, teams, &repos, None, None, 10)
            .await
            .unwrap();
        let count = issues.count_team_assigned_issues(&bob, teams, &repos, None);
        assert_eq!(count.await.unwrap(), found.len() as u64);
        let mut numbers: Vec<u64> = found.into_iter().map(|(_, i)| i.number).collect();
        numbers.sort();
        numbers
    };
    assert_eq!(listed().await, [1, 2]);
    issues
        .set_issue_assignee(&game, 1, &bob, true, by(&alice), at(4), Team)
        .await
        .unwrap();
    assert_eq!(listed().await, [2]);

    // Losing access takes it off open issues only.
    access
        .remove_team_access(&admin, &game, "art")
        .await
        .unwrap();
    assert_eq!(held(1).await, none);
    assert_eq!(held(2).await, ["art"]);
    let recorded = events(Team).await.unwrap();
    let gone = recorded
        .iter()
        .find(|e| e.kind == IssueEventKind::TeamUnassigned)
        .unwrap();
    assert_eq!((gone.from.as_deref(), &gone.actor), (Some("art"), &alice));

    // Reopening takes off a team that lost access meanwhile.
    let reopened = svc
        .set_issue_state(&caller, 2, None, &access)
        .await
        .unwrap();
    assert_eq!(slugs(reopened), none);
    assert_eq!(held(2).await, none);

    grant().await.unwrap();
    assign().await;
    let writing = access_store.role_definitions(&game).await.unwrap();
    let writing = writing.get(Role::Writer).clone();
    let set = |permissions| access.set_role_permissions(&admin, &game, Role::Writer, permissions);
    let before = touched().await;
    set(Default::default()).await.unwrap();
    assert_eq!(held(1).await, none);
    assert_eq!(touched().await, before);
    set(writing).await.unwrap();

    assign().await;
    close().await;
    access.delete_team(&owner, &acme, "art").await.unwrap();
    assert_eq!(held(1).await, none);
    assert_eq!(held(2).await, ["art"]);
    // A new team of the same name is another team.
    access
        .create_team(&owner, &acme, "art", None, None)
        .await
        .unwrap();
    grant().await.unwrap();
    let set = svc.set_issue_team(&caller, 2, "art", true, &access).await;
    assert_ne!(set.unwrap().team_assignees[0].id, team);
    assert_eq!(held(2).await, ["art"]);
    let before = touched().await;
    let off = svc.set_issue_team(&caller, 2, "art", false, &access).await;
    assert_eq!(slugs(off.unwrap()), none);
    assert_eq!(touched().await, before);

    let query = AuditQuery {
        limit: 500,
        ..AuditQuery::default()
    };
    let audited = audit.list(&AuditScope::Repo(game.clone()), &query).await;
    let mut removed: Vec<String> = audited
        .unwrap()
        .into_iter()
        .filter(|e| e.action == AuditAction::IssueAssigneeRemoved)
        .map(|e| e.detail)
        .collect();
    removed.sort();
    let line = |from: &str| format!("team art removed from {from}: no access");
    assert_eq!(
        removed,
        [
            line("issue #1"),
            line("issue #1"),
            line("issue #1"),
            line("issue #2"),
            line("reopened issue #2"),
        ]
    );
}

fn org() -> AccountId {
    AccountId::new("o-acme")
}

fn org_owner() -> MilestoneOwner {
    MilestoneOwner::Organization(org())
}

fn in_org(number: u64) -> Option<(MilestoneScope, u64)> {
    Some((MilestoneScope::Organization, number))
}

/// `game` and `other`, each with a public and an internal issue in the organization's first milestone.
async fn shared_milestone(issues: &dyn IssueStore) -> (RepoId, RepoId) {
    let (game, other) = (repo(), RepoId::new("other"));
    let alice = user("alice");
    issues
        .create_milestone(&org_owner(), milestone("v1", None), by(&alice))
        .await
        .unwrap();
    for (repo, minute) in [(&game, 1), (&other, 3)] {
        for (add, visibility) in [(0, Public), (1, Internal)] {
            let new = NewIssue {
                now: at(minute + add),
                labels: Vec::new(),
                assignees: Vec::new(),
                ..new_issue("t", visibility)
            };
            let number = issues.create_issue(repo, new).await.unwrap().number;
            issues
                .set_issue_milestone(
                    repo,
                    Some(&org()),
                    number,
                    in_org(1),
                    by(&alice),
                    at(5),
                    Team,
                )
                .await
                .unwrap();
        }
    }
    (game, other)
}

pub async fn organization_milestones_number_apart_from_repository_ones(store: Store) {
    let issues = store.issues();
    let alice = user("alice");
    let create = |owner: MilestoneOwner, title: &'static str| {
        let alice = alice.clone();
        async move {
            issues
                .create_milestone(&owner, milestone(title, None), by(&alice))
                .await
        }
    };
    let own = create(own(), "v1").await.unwrap();
    let shared = create(org_owner(), "v1").await.unwrap();
    assert_ne!(own.id, shared.id);
    assert_eq!((own.number, own.scope), (1, MilestoneScope::Repository));
    assert_eq!(
        (shared.number, shared.scope),
        (1, MilestoneScope::Organization)
    );
    let taken = create(org_owner(), "V1").await;
    assert!(
        matches!(taken, Err(PynError::MilestoneExists(_))),
        "{taken:?}"
    );
    let elsewhere = MilestoneOwner::Organization(AccountId::new("o-globex"));
    assert_eq!(create(elsewhere, "v1").await.unwrap().number, 1);
    assert_eq!(create(org_owner(), "v2").await.unwrap().number, 2);
    let wanted = ["v2".to_string(), "v9".to_string()];
    for (owners, found) in [
        (vec![self::own(), org_owner()], vec!["v2"]),
        (vec![self::own()], vec![]),
    ] {
        let named = issues.milestones_named(&owners, &wanted).await;
        assert_eq!(named.unwrap(), found);
    }

    issues
        .create_issue(&repo(), new_issue("t", Public))
        .await
        .unwrap();
    let put = |org: Option<AccountId>, milestone, minute| {
        let alice = alice.clone();
        async move {
            issues
                .set_issue_milestone(
                    &repo(),
                    org.as_ref(),
                    1,
                    milestone,
                    by(&alice),
                    at(minute),
                    Team,
                )
                .await
        }
    };
    let none = put(None, in_org(1), 1).await;
    assert!(
        matches!(none, Err(PynError::MilestoneNotFound(1))),
        "{none:?}"
    );
    put(Some(org()), in_repo(1), 2).await.unwrap();
    let moved = put(Some(org()), in_org(1), 3).await.unwrap();
    let held = moved.milestone.unwrap();
    assert_eq!(
        (held.id, held.scope),
        (shared.id, MilestoneScope::Organization)
    );
    for (scope, found) in [
        (MilestoneScope::Organization, vec![1]),
        (MilestoneScope::Repository, vec![]),
    ] {
        let filter = IssueFilter {
            milestone: Some(MilestoneFilter::Number(scope, 1)),
            ..Default::default()
        };
        assert_eq!(numbers(issues, filter, Team).await, found, "{scope:?}");
    }
    let events = issues
        .issue_events(&repo(), 1, Team, None, 100)
        .await
        .unwrap();
    let named: Vec<_> = events
        .iter()
        .filter_map(|e| e.milestone.map(|m| (e.kind, m.id, m.scope)))
        .collect();
    use IssueEventKind::{Demilestoned, Milestoned};
    assert_eq!(
        named,
        [
            (Milestoned, own.id, MilestoneScope::Repository),
            (Demilestoned, own.id, MilestoneScope::Repository),
            (Milestoned, shared.id, MilestoneScope::Organization),
        ]
    );
}

pub async fn organization_milestone_counts_follow_what_the_reader_sees(store: Store) {
    let issues = store.issues();
    let (game, other) = shared_milestone(issues).await;
    let empty = issues
        .create_milestone(&org_owner(), milestone("empty", None), by(&user("alice")))
        .await
        .unwrap();
    assert_eq!(empty.number, 2);
    let mut held = issues.milestoned_repos(&org()).await.unwrap();
    held.sort();
    assert_eq!(held, [game.clone(), other.clone()]);

    let both = IssueRepos {
        team: vec![game.clone()],
        outsider: vec![other.clone()],
    };
    let closed = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&game, 1, closed, by(&user("alice")), at(6), Team)
        .await
        .unwrap();
    for (repos, counts, list) in [
        (
            both.clone(),
            (2, 1),
            vec![(other.clone(), 1), (game.clone(), 2), (game.clone(), 1)],
        ),
        (
            IssueRepos::one(&other, Outsider),
            (1, 0),
            vec![(other.clone(), 1)],
        ),
        (IssueRepos::default(), (0, 0), vec![]),
    ] {
        let one = issues.get_milestone(&org_owner(), 1, &repos).await.unwrap();
        assert_eq!((one.open_issues, one.closed_issues), counts, "{repos:?}");
        let (owner, repos) = (org_owner(), &repos);
        let listed = |held| issues.list_milestones(&owner, None, repos, held, None, 100);
        let numbers =
            |m: Vec<crate::issue::Milestone>| m.iter().map(|m| m.number).collect::<Vec<_>>();
        assert_eq!(numbers(listed(false).await.unwrap()), [1, 2]);
        let holding: Vec<u64> = if list.is_empty() { vec![] } else { vec![1] };
        assert_eq!(numbers(listed(true).await.unwrap()), holding);
        let count = issues
            .count_milestones(&org_owner(), None, repos, true)
            .await
            .unwrap();
        assert_eq!(count, holding.len() as u64);

        let mut seen = Vec::new();
        let mut after = None;
        loop {
            let page = issues
                .list_milestone_issues(&org(), 1, repos, None, after.as_ref(), 1)
                .await
                .unwrap();
            let Some((repo, issue)) = page.into_iter().next() else {
                break;
            };
            after = Some(ItemCursor {
                at: issue.created_at,
                repo: repo.clone(),
                number: issue.number,
            });
            seen.push((repo, issue.number));
        }
        assert_eq!(seen, list, "{repos:?}");
        let total = issues
            .count_milestone_issues(&org(), 1, repos, None)
            .await
            .unwrap();
        assert_eq!(total, list.len() as u64);
    }
    let open = issues
        .count_milestone_issues(&org(), 1, &both, Some(IssueState::Open))
        .await
        .unwrap();
    assert_eq!(open, 2);
    let missing = issues
        .list_milestone_issues(&org(), 9, &both, None, None, 10)
        .await;
    assert!(matches!(missing, Err(PynError::MilestoneNotFound(9))));
}

pub async fn deleting_an_organization_milestone_takes_every_repositorys_issues_out(store: Store) {
    let issues = store.issues();
    let (game, other) = shared_milestone(issues).await;
    let alice = user("alice");
    issues
        .delete_milestone(&org_owner(), 1, by(&alice), at(7))
        .await
        .unwrap();
    for repo in [&game, &other] {
        for number in [1, 2] {
            let issue = issues.get_issue(repo, number, Team).await.unwrap().unwrap();
            assert_eq!((issue.milestone, issue.updated_at), (None, at(7)));
            let events = issues.issue_events(repo, number, Team, None, 100).await;
            let last = events.unwrap().pop().unwrap();
            assert_eq!(
                (last.kind, last.from.as_deref(), last.at),
                (IssueEventKind::Demilestoned, Some("v1"), at(7))
            );
        }
    }
    let history = issues
        .milestone_events(&org_owner(), None, 100)
        .await
        .unwrap();
    assert!(
        history
            .iter()
            .any(|e| e.kind == MilestoneEventKind::Deleted)
    );
}

pub async fn deleting_a_repository_keeps_the_organizations_milestones(store: Store) {
    let issues = store.issues();
    let (game, other) = shared_milestone(issues).await;
    for repo in [&game, &other] {
        let record = super::repo_record(repo.as_str(), "acme", repo.as_str());
        store.create_repo(record).await.unwrap();
    }
    assert!(super::delete_repo(&store, &game).await);
    let repos = IssueRepos::one(&other, Team);
    let one = issues.get_milestone(&org_owner(), 1, &repos).await.unwrap();
    assert_eq!((one.title.as_str(), one.open_issues), ("v1", 2));
    assert_eq!(issues.milestoned_repos(&org()).await.unwrap(), [other]);
    let history = issues.milestone_events(&org_owner(), None, 100).await;
    assert_eq!(history.unwrap().len(), 1);
}

pub async fn an_issue_is_created_with_its_labels_and_assignees(store: Store) {
    let h = harness(store);
    let issues = h.store.issues();
    let bug = issues.create_label(&repo(), label("bug")).await.unwrap();
    let new = NewIssue {
        labels: vec![bug.id, bug.id + 1000],
        assignees: vec![user("alice")],
        ..new_issue("t", Public)
    };
    let made = issues.create_issue(&repo(), new).await.unwrap();
    assert_eq!(made.labels, [bug]);
    assert_eq!(made.assignees, [user("alice")]);
    let read = issues.get_issue(&repo(), made.number, Team).await.unwrap();
    assert_eq!(read.unwrap().labels, made.labels);
    let events = issues
        .issue_events(&repo(), made.number, Team, None, 10)
        .await
        .unwrap();
    let kinds: Vec<_> = events.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [IssueEventKind::Labeled, IssueEventKind::Assigned]);
}
