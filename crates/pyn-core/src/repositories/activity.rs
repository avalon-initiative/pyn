//! Recent activity across the repositories a caller takes part in or watches.

use super::*;
use crate::activity::{Activity, ActivityEvent, ActivityKind, ActivityQuery};
use crate::audit::AuditQuery;
use crate::watch::WatchLevel;

impl Repositories {
    /// Newest first across the repositories where the caller holds a role or watches, that they may still read and their
    /// credential covers. Access changes show only where they hold `view_audit` or `manage_users`, pull requests where
    /// the credential may read them.
    pub async fn activity(&self, who: &Identity, query: &ActivityQuery) -> Result<Vec<Activity>> {
        if query.name.is_some() && query.owner.is_none() {
            return Err(PynError::InvalidRequest(
                "a repository name needs its owner".into(),
            ));
        }
        let mut ids: HashSet<crate::RepoId> = match who.credential {
            Credential::Service(_) => return Ok(Vec::new()),
            Credential::Unrestricted => HashSet::new(),
            _ => self.access.repos_of(&who.user).await?.into_iter().collect(),
        };
        ids.extend(
            self.access
                .watched_by(&who.user)
                .await?
                .into_iter()
                .filter(|(_, level, _)| *level != WatchLevel::Ignore)
                .map(|(id, _, _)| id),
        );
        let every = matches!(who.credential, Credential::Unrestricted);
        let mut repos = HashMap::new();
        let mut outsiders = HashSet::new();
        let (mut readable, mut managed, mut with_pulls) = (Vec::new(), Vec::new(), Vec::new());
        let candidates = if every {
            self.meta.list_repos(query.owner.as_ref()).await?
        } else {
            let ids: Vec<_> = ids.iter().cloned().collect();
            self.meta
                .repos_by_id(&ids)
                .await?
                .into_iter()
                .filter(|r| query.owner.as_ref().is_none_or(|o| *o == r.owner))
                .collect()
        };
        let candidates: Vec<_> = candidates
            .into_iter()
            .filter(|r| query.name.as_ref().is_none_or(|n| *n == r.name))
            .filter(|r| match &who.credential {
                Credential::Token(t) => t.covers(&r.id, &r.owner),
                _ => true,
            })
            .collect();
        let held = self.principals_for(&candidates, Some(who)).await?;
        for (record, held) in candidates.into_iter().zip(held) {
            let Some(held) = held else {
                continue;
            };
            if !held.has(Permission::Read) {
                continue;
            }
            if record.visibility == Visibility::Public
                || who
                    .require_grant(crate::access::needs::CONTENTS_READ)
                    .is_ok()
            {
                with_pulls.push(record.id.clone());
            }
            let scope = AuditScope::Repo(record.id.clone());
            if held.has(Permission::ViewAudit) || held.has(Permission::ManageUsers) {
                managed.push(scope);
            } else {
                readable.push(scope);
            }
            if held.outsider {
                outsiders.insert(record.id.clone());
            }
            repos.insert(record.id.clone(), record);
        }
        let kinds: Vec<_> = match query.kind {
            Some(kind) => vec![kind],
            None => ActivityKind::ALL.to_vec(),
        };
        let mut found = Vec::new();
        if kinds.contains(&ActivityKind::Pull) {
            let pulls = self
                .meta
                .pulls()
                .pull_activity(&with_pulls, query.before, query.limit)
                .await?;
            found.extend(
                pulls
                    .into_iter()
                    .map(|p| (p.repo.clone(), ActivityKind::Pull, ActivityEvent::Pull(p))),
            );
        }
        for (scopes, access) in [(managed, true), (readable, false)] {
            let actions: Vec<_> = kinds
                .iter()
                .filter(|k| access || **k != ActivityKind::Access)
                .flat_map(|k| k.actions().iter().copied())
                .collect();
            if scopes.is_empty() || actions.is_empty() {
                continue;
            }
            let audit = AuditQuery {
                actions,
                before: query.before,
                limit: query.limit,
                ..AuditQuery::default()
            };
            for (scope, event) in self.audit.list_across(&scopes, &audit).await? {
                if let (AuditScope::Repo(id), Some(kind)) = (scope, ActivityKind::of(event.action))
                {
                    found.push((id, kind, ActivityEvent::Audit(event)));
                }
            }
        }
        found.sort_by_key(|(_, _, e)| std::cmp::Reverse(e.id()));
        found.truncate(query.limit);
        Ok(found
            .into_iter()
            .filter_map(|(id, kind, event)| {
                Some(Activity {
                    repo: repos.get(&id)?.clone(),
                    kind,
                    outsider: outsiders.contains(&id),
                    event,
                })
            })
            .collect())
    }
}
