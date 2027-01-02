//! The organization directory: members find people and teams. Repositories never appear in it.

use super::*;
use crate::access::GrantNeed;
use crate::access::needs::{ACCOUNT_PROFILE_WRITE, ORG_MEMBERS_READ, ORG_TEAMS_READ};
use crate::profile::{ContactDetails, OwnerProfile, Profile};

/// A member as the directory lists them, with the profile anyone may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryPerson {
    pub user: UserId,
    pub profile: Profile,
}

/// A team on a person's card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardTeam {
    pub slug: String,
    pub name: String,
    pub lead: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryCard {
    pub person: DirectoryPerson,
    /// Ordered by slug.
    pub teams: Vec<CardTeam>,
    pub contact: ContactDetails,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryTeam {
    pub team: TeamRecord,
    pub leads: Vec<DirectoryPerson>,
    pub member_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryTeamPage {
    pub team: TeamRecord,
    /// Each with whether they lead: leads first, then by user name.
    pub members: Vec<(DirectoryPerson, bool)>,
}

impl AccessService {
    /// Members only: anyone else is answered as if there were no such organization.
    async fn require_directory(
        &self,
        actor: &Identity,
        org: &UserId,
        needs: &[GrantNeed],
    ) -> Result<()> {
        for need in needs {
            actor.require_org_grant(org, *need)?;
        }
        self.org(org).await?;
        match self.store.org_role(org, &actor.user).await? {
            Some(_) => Ok(()),
            None => Err(PynError::OrgNotFound(org.to_string())),
        }
    }

    /// The active accounts among `users`, in their order.
    async fn directory_people(&self, users: &[UserId]) -> Result<Vec<DirectoryPerson>> {
        let found = self.store.owner_profiles(users).await?;
        Ok(found
            .into_iter()
            .filter_map(|found| match found? {
                (a, OwnerProfile::User(p)) if a.status() == AccountStatus::Active => {
                    Some(DirectoryPerson {
                        user: a.user,
                        profile: p.public_view(),
                    })
                }
                _ => None,
            })
            .collect())
    }

    /// One page of members by user name, and the next cursor. `query` matches user names and visible display names.
    pub async fn directory_search_people(
        &self,
        actor: &Identity,
        org: &UserId,
        query: Option<&str>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<DirectoryPerson>, Option<String>)> {
        self.require_directory(actor, org, &[ORG_MEMBERS_READ])
            .await?;
        let query = super::profile::search_term(query)?;
        let mut users: Vec<UserId> = self
            .store
            .org_members(org)
            .await?
            .into_iter()
            .map(|(user, _)| user)
            .filter(|u| after.is_none_or(|a| u.as_str() > a))
            .collect();
        users.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut people = self.directory_people(&users).await?;
        if let Some(q) = &query {
            people.retain(|p| {
                let name = p.profile.fields.display_name.as_deref();
                p.user.as_str().to_lowercase().contains(q)
                    || name.is_some_and(|n| n.to_lowercase().contains(q))
            });
        }
        Ok(crate::paging::cut(people, limit, |p| p.user.to_string()))
    }

    pub async fn directory_card(
        &self,
        actor: &Identity,
        org: &UserId,
        user: &UserId,
    ) -> Result<DirectoryCard> {
        self.require_directory(actor, org, &[ORG_MEMBERS_READ, ORG_TEAMS_READ])
            .await?;
        let missing = || PynError::UserNotFound(user.to_string());
        if self.store.org_role(org, user).await?.is_none() {
            return Err(missing());
        }
        let person = self
            .directory_people(std::slice::from_ref(user))
            .await?
            .pop()
            .ok_or_else(missing)?;
        let mine = self.store.teams_of(org, &person.user).await?;
        let mut teams = Vec::new();
        for team in self.store.teams(org).await? {
            if mine.contains(&team.slug) {
                let leads = self.store.team_leads(org, &team.slug).await?;
                teams.push(CardTeam {
                    lead: leads.contains(&person.user),
                    slug: team.slug,
                    name: team.name,
                });
            }
        }
        teams.sort_by(|a, b| a.slug.cmp(&b.slug));
        let contact = self.store.contact(&person.user).await?;
        Ok(DirectoryCard {
            person,
            teams,
            contact,
        })
    }

    /// One page of teams by slug, and the next cursor. `query` matches names, slugs and descriptions.
    pub async fn directory_search_teams(
        &self,
        actor: &Identity,
        org: &UserId,
        query: Option<&str>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<DirectoryTeam>, Option<String>)> {
        self.require_directory(actor, org, &[ORG_TEAMS_READ])
            .await?;
        let query = super::profile::search_term(query)?;
        let mut teams = self.store.teams(org).await?;
        teams.retain(|t| {
            after.is_none_or(|a| t.slug.as_str() > a)
                && query.as_deref().is_none_or(|q| {
                    [&t.name, &t.slug, &t.description]
                        .iter()
                        .any(|text| text.to_lowercase().contains(q))
                })
        });
        teams.sort_by(|a, b| a.slug.cmp(&b.slug));
        let (teams, next) = crate::paging::cut(teams, limit, |t| t.slug.clone());
        let mut out = Vec::with_capacity(teams.len());
        for team in teams {
            let page = self.directory_members(org, team).await?;
            out.push(DirectoryTeam {
                member_count: page.members.len(),
                leads: (page.members.into_iter())
                    .filter_map(|(p, lead)| lead.then_some(p))
                    .collect(),
                team: page.team,
            });
        }
        Ok((out, next))
    }

    pub async fn directory_team(
        &self,
        actor: &Identity,
        org: &UserId,
        slug: &str,
    ) -> Result<DirectoryTeamPage> {
        self.require_directory(actor, org, &[ORG_TEAMS_READ])
            .await?;
        let team = self.require_team(org, slug).await?;
        self.directory_members(org, team).await
    }

    async fn directory_members(&self, org: &UserId, team: TeamRecord) -> Result<DirectoryTeamPage> {
        let mut users = self.store.team_members(org, &team.slug).await?;
        let leads = self.store.team_leads(org, &team.slug).await?;
        users.sort_by_key(|u| (!leads.contains(u), u.to_string()));
        let members = (self.directory_people(&users).await?.into_iter())
            .map(|p| {
                let lead = leads.contains(&p.user);
                (p, lead)
            })
            .collect();
        Ok(DirectoryTeamPage { team, members })
    }

    /// The actor's own contact details.
    pub async fn own_contact(&self, actor: &Identity) -> Result<ContactDetails> {
        actor.require_account_grant(ACCOUNT_PROFILE_WRITE)?;
        self.store.contact(&actor.user).await
    }

    pub async fn update_contact(
        &self,
        actor: &Identity,
        contact: ContactDetails,
    ) -> Result<ContactDetails> {
        actor.require_account_grant(ACCOUNT_PROFILE_WRITE)?;
        let contact = contact.validated()?;
        self.account_id(&actor.user).await?;
        self.store
            .save_contact(&actor.user, &contact, self.clock.now())
            .await?;
        self.store.contact(&actor.user).await
    }
}
