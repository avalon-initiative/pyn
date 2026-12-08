//! Who can be asked to review a pull request: the accounts and teams whose role grants `checkin`.

use std::collections::BTreeSet;

use super::*;
use crate::profile::{OwnerProfile, Profile};

/// What narrows a candidate listing. `query` matches names and visible display names, `team` keeps one team's people.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReviewerSearch<'a> {
    pub query: Option<&'a str>,
    pub team: Option<&'a str>,
    pub after: Option<&'a str>,
    pub limit: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewerCandidates {
    /// Account names with their public profile, ordered by name.
    pub reviewers: Vec<(UserId, Profile)>,
    /// The teams with at least one candidate, ordered by slug; not paged.
    pub teams: Vec<TeamRecord>,
    pub next_after: Option<String>,
}

impl AccessService {
    /// Active accounts other than `author` whose role grants `checkin`. The caller checks that `actor` may ask for
    /// reviews; teams are listed only to a member of the owning organization whose credential may read its teams.
    pub async fn reviewer_candidates(
        &self,
        actor: &Identity,
        repo: &RepoId,
        author: &UserId,
        search: ReviewerSearch<'_>,
    ) -> Result<ReviewerCandidates> {
        let query = profile::search_term(search.query)?;
        let matches = |text: &str| {
            query
                .as_deref()
                .is_none_or(|q| text.to_lowercase().contains(q))
        };
        let definitions = self.store.role_definitions(repo).await?;
        let grants_checkin = |role: Role| definitions.get(role).contains(&Permission::Checkin);
        let names: Vec<UserId> = self
            .role_holders(repo)
            .await?
            .into_iter()
            .filter(|(user, (role, _))| user != author && grants_checkin(*role))
            .map(|(user, _)| user)
            .collect();
        let profiles = self.store.owner_profiles(&names).await?;
        let mut eligible: Vec<(UserId, Profile)> = names
            .into_iter()
            .zip(profiles)
            .filter_map(|(user, found)| match found? {
                (a, OwnerProfile::User(p)) if a.status() == AccountStatus::Active => {
                    Some((user, p.public_view()))
                }
                _ => None,
            })
            .collect();

        let mut teams = Vec::new();
        let mut picked: Option<BTreeSet<UserId>> = None;
        let owner = match &self.registry {
            Some(registry) => registry.get_repo(repo).await?.map(|r| r.owner),
            None => None,
        };
        if let Some(org) = &owner
            && actor.require_org_grant(org, ORG_TEAMS_READ).is_ok()
            && self.store.org_role(org, &actor.user).await?.is_some()
        {
            let candidates: BTreeSet<&UserId> = eligible.iter().map(|(u, _)| u).collect();
            for (slug, role) in self.store.team_grants(repo).await? {
                if !grants_checkin(role) {
                    continue;
                }
                let members: BTreeSet<UserId> = self
                    .store
                    .team_members(org, &slug)
                    .await?
                    .into_iter()
                    .filter(|u| candidates.contains(u))
                    .collect();
                if members.is_empty() {
                    continue;
                }
                let Some(team) = self.store.team(org, &slug).await? else {
                    continue;
                };
                if search.team == Some(slug.as_str()) {
                    picked = Some(members);
                }
                if matches(&team.slug) || matches(&team.name) {
                    teams.push(team);
                }
            }
        }
        if let Some(slug) = search.team {
            // One answer for every team not in the list, so a slug cannot be probed.
            let Some(members) = picked else {
                return Err(PynError::TeamNotFound {
                    org: owner.map(|o| o.to_string()).unwrap_or_default(),
                    team: slug.to_string(),
                });
            };
            eligible.retain(|(u, _)| members.contains(u));
        }

        eligible.retain(|(user, p)| {
            search.after.is_none_or(|a| user.as_str() > a)
                && (matches(user.as_str()) || p.fields.display_name.as_deref().is_some_and(matches))
        });
        let (reviewers, next_after) =
            crate::paging::cut(eligible, search.limit, |(u, _)| u.to_string());
        Ok(ReviewerCandidates {
            reviewers,
            teams,
            next_after,
        })
    }
}
