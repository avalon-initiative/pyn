//! Teams: flat groups of an organization's members that hold one role per repository the organization owns.

use super::*;
use crate::Visibility;
use crate::access::team;
use crate::repo::RepoRecord;
use crate::types::TeamId;

/// A team with its members and the repositories it holds a role in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamDetail {
    pub team: TeamRecord,
    /// Ordered by user name.
    pub members: Vec<UserId>,
    /// The members who lead the team, ordered by user name.
    pub leads: Vec<UserId>,
    pub repos: Vec<(RepoRecord, Role)>,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_manage_members: bool,
}

impl AccessService {
    /// The team's details; repositories the actor could not open are left out.
    async fn team_detail(&self, actor: &Identity, team: TeamRecord) -> Result<TeamDetail> {
        let members = self.store.team_members(&team.org, &team.slug).await?;
        let leads = self.store.team_leads(&team.org, &team.slug).await?;
        // The same rules the writes enforce.
        let writes = actor.require_org_grant(&team.org, ORG_TEAMS_WRITE).is_ok()
            && !self
                .store
                .account(&team.org)
                .await?
                .is_some_and(|a| a.is_frozen());
        let owner = self.store.org_role(&team.org, &actor.user).await? == Some(OrgRole::Owner);
        let mut repos = Vec::new();
        if let Some(registry) = &self.registry {
            for (id, role) in self.store.team_repos(&team.org, &team.slug).await? {
                if let MaybeKnown::Known(role) = role
                    && let Some(record) = registry.get_repo(&id).await?
                    && self.can_open(actor, &record).await?
                {
                    repos.push((record, role));
                }
            }
        }
        let manages = writes && (owner || leads.contains(&actor.user));
        Ok(TeamDetail {
            team,
            can_edit: manages,
            can_delete: writes && owner,
            can_manage_members: manages,
            members,
            leads,
            repos,
        })
    }

    /// A public repository, or one where the actor holds any permission.
    async fn can_open(&self, actor: &Identity, record: &RepoRecord) -> Result<bool> {
        if record.visibility == Visibility::Public {
            return Ok(true);
        }
        match self.principal_in(&record.id, actor).await {
            Ok(p) => Ok(!p.permissions.is_empty()),
            Err(PynError::Unauthenticated(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(super) async fn require_team(&self, org: &UserId, slug: &str) -> Result<TeamRecord> {
        self.store
            .team(org, slug)
            .await?
            .ok_or_else(|| PynError::TeamNotFound {
                org: org.to_string(),
                team: slug.to_string(),
            })
    }

    /// The organization's teams, ordered by slug. Any member of the organization may list them.
    pub async fn teams(&self, actor: &Identity, org: &UserId) -> Result<Vec<TeamDetail>> {
        actor.require_org_grant(org, ORG_TEAMS_READ)?;
        self.org(org).await?;
        if self.store.org_role(org, &actor.user).await?.is_none() {
            return Err(PynError::NotOrgMember(org.to_string()));
        }
        let mut out = Vec::new();
        for t in self.store.teams(org).await? {
            out.push(self.team_detail(actor, t).await?);
        }
        Ok(out)
    }

    pub async fn team(&self, actor: &Identity, org: &UserId, slug: &str) -> Result<TeamDetail> {
        actor.require_org_grant(org, ORG_TEAMS_READ)?;
        self.org(org).await?;
        if self.store.org_role(org, &actor.user).await?.is_none() {
            return Err(PynError::NotOrgMember(org.to_string()));
        }
        let t = self.require_team(org, slug).await?;
        self.team_detail(actor, t).await
    }

    /// The organization's team records, for callers that resolve stored team ids.
    pub(crate) async fn team_records(&self, org: &UserId) -> Result<Vec<TeamRecord>> {
        self.store.teams(org).await
    }

    /// Whether the user leads the team; false when there is no such team. Grants no repository access.
    pub async fn is_team_lead(&self, org: &UserId, slug: &str, user: &UserId) -> Result<bool> {
        Ok(self.store.team_leads(org, slug).await?.contains(user))
    }

    /// Organization owners and the team's leads.
    async fn require_team_manager(&self, actor: &Identity, org: &UserId, slug: &str) -> Result<()> {
        actor.require_org_grant(org, ORG_TEAMS_WRITE)?;
        self.org(org).await?;
        if !self.is_team_lead(org, slug, &actor.user).await? {
            self.require_org_owner(org, &actor.user).await?;
        }
        self.ensure_owner_writable(org).await
    }

    async fn require_team_admin(&self, actor: &Identity, org: &UserId) -> Result<()> {
        actor.require_org_grant(org, ORG_TEAMS_WRITE)?;
        self.org(org).await?;
        self.require_org_owner(org, &actor.user).await?;
        self.ensure_owner_writable(org).await
    }

    /// Creates a team with no members; the slug is derived from the name when left out. Organization owners only.
    pub async fn create_team(
        &self,
        actor: &Identity,
        org: &UserId,
        name: &str,
        slug: Option<&str>,
        description: Option<&str>,
    ) -> Result<TeamDetail> {
        self.require_team_admin(actor, org).await?;
        let name = team::validate_name(name)?;
        let slug = match slug {
            Some(slug) => team::validate_slug(slug)?,
            None => team::derive_slug(&name)?,
        };
        let record = TeamRecord {
            id: TeamId::generate()?,
            org: org.clone(),
            name,
            description: team::validate_description(description.unwrap_or_default())?,
            slug,
            created_at: self.clock.now(),
        };
        if !self.store.create_team(record.clone()).await? {
            return Err(PynError::TeamExists {
                org: org.to_string(),
                team: record.slug,
            });
        }
        let detail = format!("team {} created", record.slug);
        self.record(
            AuditScope::Org(org.clone()),
            actor.into(),
            AuditAction::TeamCreated,
            detail,
        )
        .await?;
        self.team_detail(actor, record).await
    }

    /// Changes a team's name and description; fields left out stay. Organization owners and the team's leads.
    pub async fn update_team(
        &self,
        actor: &Identity,
        org: &UserId,
        slug: &str,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<TeamDetail> {
        self.require_team_manager(actor, org, slug).await?;
        let mut record = self.require_team(org, slug).await?;
        if let Some(name) = name {
            record.name = team::validate_name(name)?;
        }
        if let Some(description) = description {
            record.description = team::validate_description(description)?;
        }
        if !self.store.update_team(&record).await? {
            return Err(PynError::TeamNotFound {
                org: org.to_string(),
                team: slug.to_string(),
            });
        }
        if let Some(registry) = &self.registry {
            let issues = registry.issues();
            let renamed = self
                .retried(|| issues.rename_assigned_team(&record.id, &record.name))
                .await;
            if let Err(error) = renamed {
                tracing::warn!(%org, team = %slug, %error, "team assignments keep the old name");
            }
        }
        let detail = format!("team {slug} updated");
        self.record(
            AuditScope::Org(org.clone()),
            actor.into(),
            AuditAction::TeamUpdated,
            detail,
        )
        .await?;
        self.team_detail(actor, record).await
    }

    /// Deletes a team, its memberships and its repository roles. Organization owners only.
    pub async fn delete_team(&self, actor: &Identity, org: &UserId, slug: &str) -> Result<()> {
        self.require_team_admin(actor, org).await?;
        self.require_team(org, slug).await?;
        let repos = self.store.team_repos(org, slug).await?;
        let rules = self
            .rules_note(
                org,
                &crate::repo_policy::CreationSubject::Team(slug.to_string()),
            )
            .await?;
        let mut dropped = Vec::new();
        for (id, role) in &repos {
            let note = format!("team {slug} removed with the team (was {role})");
            if let Some(build) = self
                .member_event(id, &actor.user, move |_| {
                    Some(("team_access_removed", note.clone()))
                })
                .await?
                && let Some(draft) = build(Some(*role))?
            {
                dropped.push(draft);
            }
        }
        let members = self.store.team_members(org, slug).await?;
        if !self
            .store
            .delete_team_with_events(org, slug, &dropped)
            .await?
        {
            return Err(PynError::TeamNotFound {
                org: org.to_string(),
                team: slug.to_string(),
            });
        }
        let audited = async {
            let mut detail = format!("team {slug} deleted{rules}");
            if let Some(registry) = &self.registry
                && !repos.is_empty()
            {
                let mut addresses = Vec::new();
                for (id, role) in &repos {
                    let note = format!("team {slug} removed with the team (was {role})");
                    self.record(id, actor.into(), AuditAction::TeamAccessRemoved, note)
                        .await?;
                    if let Some(record) = registry.get_repo(id).await? {
                        addresses.push(record.address());
                    }
                }
                detail.push_str(&format!("; access dropped in {}", join(addresses.iter())));
            }
            self.record(
                AuditScope::Org(org.clone()),
                actor.into(),
                AuditAction::TeamDeleted,
                detail,
            )
            .await
        }
        .await;
        let ids: Vec<RepoId> = repos.into_iter().map(|(id, _)| id).collect();
        self.unassign_roleless(&ids, &members, actor.into()).await;
        self.unassign_teamless(&ids, None, actor.into()).await;
        audited
    }

    /// Puts an organization member in the team; adding someone already in it changes nothing.
    pub async fn add_team_member(
        &self,
        actor: &Identity,
        org: &UserId,
        slug: &str,
        user: &UserId,
    ) -> Result<()> {
        self.require_team_manager(actor, org, slug).await?;
        self.require_team(org, slug).await?;
        if self.store.org_role(org, user).await?.is_none() {
            return Err(PynError::UserNotOrgMember {
                org: org.to_string(),
                user: user.to_string(),
            });
        }
        if !self
            .store
            .add_team_member(org, slug, &actor.user, user)
            .await?
        {
            return Ok(());
        }
        let detail = format!("{user} added to team {slug}");
        let audited = self
            .record(
                AuditScope::Org(org.clone()),
                actor.into(),
                AuditAction::TeamMemberAdded,
                detail,
            )
            .await;
        self.unassign_in_team(org, slug, user, actor.into()).await;
        audited
    }

    /// Makes a team member a lead or a plain member. Organization owners and the team's leads.
    pub async fn set_team_member_role(
        &self,
        actor: &Identity,
        org: &UserId,
        slug: &str,
        user: &UserId,
        role: TeamRole,
    ) -> Result<()> {
        self.require_team_manager(actor, org, slug).await?;
        self.require_team(org, slug).await?;
        let old = self
            .store
            .set_team_member_role(org, slug, &actor.user, user, role)
            .await?
            .ok_or_else(|| PynError::TeamMemberNotFound {
                team: slug.to_string(),
                user: user.to_string(),
            })?;
        if old == role {
            return Ok(());
        }
        let detail = format!("{user} in team {slug}: {old} -> {role}");
        self.record(
            AuditScope::Org(org.clone()),
            actor.into(),
            AuditAction::TeamMemberRoleChanged,
            detail,
        )
        .await
    }

    /// Takes the person out of the team, which ends any access they had through it.
    pub async fn remove_team_member(
        &self,
        actor: &Identity,
        org: &UserId,
        slug: &str,
        user: &UserId,
    ) -> Result<()> {
        self.require_team_manager(actor, org, slug).await?;
        self.require_team(org, slug).await?;
        if !self
            .store
            .remove_team_member(org, slug, &actor.user, user)
            .await?
        {
            return Err(PynError::TeamMemberNotFound {
                team: slug.to_string(),
                user: user.to_string(),
            });
        }
        let detail = format!("{user} removed from team {slug}");
        let audited = self
            .record(
                AuditScope::Org(org.clone()),
                actor.into(),
                AuditAction::TeamMemberRemoved,
                detail,
            )
            .await;
        self.unassign_in_team(org, slug, user, actor.into()).await;
        audited
    }

    /// `unassign_roleless` for one account over the repositories of a team.
    async fn unassign_in_team(&self, org: &UserId, slug: &str, user: &UserId, actor: Actor<'_>) {
        match self.retried(|| self.store.team_repos(org, slug)).await {
            Ok(repos) => {
                let ids: Vec<RepoId> = repos.into_iter().map(|(id, _)| id).collect();
                self.unassign_roleless(&ids, std::slice::from_ref(user), actor)
                    .await;
            }
            Err(e) => {
                tracing::warn!(%org, %user, error = %e, "issue assignees were not updated");
            }
        }
    }

    /// Unassigns over one repository the members of a team, and teams without access.
    async fn unassign_team_on(&self, org: &UserId, slug: &str, repo: &RepoId, actor: Actor<'_>) {
        self.unassign_teamless(std::slice::from_ref(repo), None, actor)
            .await;
        match self.retried(|| self.store.team_members(org, slug)).await {
            Ok(members) => {
                self.unassign_roleless(std::slice::from_ref(repo), &members, actor)
                    .await
            }
            Err(e) => tracing::warn!(%repo, error = %e, "issue assignees were not updated"),
        }
    }

    /// The organization that owns `repo`; `NotOrgRepo` when a user owns it.
    pub(super) async fn repo_org(&self, repo: &RepoId) -> Result<(UserId, String)> {
        let record = match &self.registry {
            Some(registry) => registry.get_repo(repo).await?,
            None => None,
        }
        .ok_or_else(|| PynError::RepoNotFound(repo.to_string()))?;
        if !self.is_org(&record.owner).await? {
            return Err(PynError::NotOrgRepo(record.address()));
        }
        Ok((record.owner.clone(), record.address()))
    }

    /// Team slugs are for members and server administrators; anyone else gets the same answer for every slug.
    async fn require_team_standing(&self, actor: &Principal, org: &UserId) -> Result<()> {
        if self.store.org_role(org, &actor.user).await?.is_some()
            || self
                .store
                .account(&actor.user)
                .await?
                .is_some_and(|a| a.is_admin)
        {
            return Ok(());
        }
        Err(PynError::NotOrgMember(org.to_string()))
    }

    /// The teams holding a role in the repository with their roles, ordered by slug.
    pub async fn repo_teams(
        &self,
        actor: &Principal,
        repo: &RepoId,
    ) -> Result<Vec<(TeamRecord, Role)>> {
        actor.require(Permission::ManageUsers)?;
        let Some(registry) = &self.registry else {
            return Ok(Vec::new());
        };
        let Some(record) = registry.get_repo(repo).await? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for (slug, role) in self.store.team_grants(repo).await? {
            if let Some(t) = self.store.team(&record.owner, &slug).await? {
                out.push((t, role));
            }
        }
        Ok(out)
    }

    /// Gives a team of the owning organization `role` in the repository, like a direct grant but for its members.
    pub async fn set_team_access(
        &self,
        actor: &Principal,
        repo: &RepoId,
        slug: &str,
        role: Role,
    ) -> Result<()> {
        actor.require(Permission::ManageUsers)?;
        let (org, address) = self.repo_org(repo).await?;
        self.require_team_standing(actor, &org).await?;
        self.ensure_repo_writable(repo).await?;
        self.require_team(&org, slug).await?;
        self.require_can_grant(actor, repo, role).await?;
        if let Some(current) = self.store.team_role(repo, slug).await?
            && !self.exempt_from_rank(actor, repo).await?
        {
            self.require_outranks(actor, repo, current).await?;
        }
        let name = slug.to_string();
        let events = self
            .member_event(repo, &actor.user, move |before| match before {
                None => Some(("team_access_set", format!("team {name} added as {role}"))),
                Some(old) if old != MaybeKnown::Known(role) => {
                    Some(("team_access_set", format!("team {name}: {old} -> {role}")))
                }
                Some(_) => None,
            })
            .await?;
        let before = self
            .store
            .set_team_role_with_events(repo, &org, slug, role, events.as_deref())
            .await?;
        if before == Some(MaybeKnown::Known(role)) {
            return Ok(());
        }
        let (org_note, repo_note) = match before {
            None => (
                format!("team {slug} granted {role} on {address}"),
                format!("team {slug} added as {role}"),
            ),
            Some(old) => (
                format!("team {slug} on {address}: {old} -> {role}"),
                format!("team {slug}: {old} -> {role}"),
            ),
        };
        let audited = async {
            self.record(
                AuditScope::Org(org.clone()),
                actor.into(),
                AuditAction::TeamAccessSet,
                org_note,
            )
            .await?;
            self.record(repo, actor.into(), AuditAction::TeamAccessSet, repo_note)
                .await
        }
        .await;
        self.unassign_team_on(&org, slug, repo, actor.into()).await;
        audited
    }

    /// Takes a team's role in the repository away. The actor must be able to grant the role being removed.
    pub async fn remove_team_access(
        &self,
        actor: &Principal,
        repo: &RepoId,
        slug: &str,
    ) -> Result<()> {
        actor.require(Permission::ManageUsers)?;
        let (org, address) = self.repo_org(repo).await?;
        self.require_team_standing(actor, &org).await?;
        self.ensure_repo_writable(repo).await?;
        self.require_team(&org, slug).await?;
        if let Some(old) = self.store.team_role(repo, slug).await?
            && !self.exempt_from_rank(actor, repo).await?
        {
            self.require_outranks(actor, repo, old).await?;
        }
        let name = slug.to_string();
        let events = self
            .member_event(repo, &actor.user, move |before| {
                before.map(|old| {
                    (
                        "team_access_removed",
                        format!("team {name} removed (was {old})"),
                    )
                })
            })
            .await?;
        let Some(old) = self
            .store
            .remove_team_role_with_events(repo, &org, slug, events.as_deref())
            .await?
        else {
            return Ok(());
        };
        let org_note = format!("team {slug} lost {old} on {address}");
        let repo_note = format!("team {slug} removed (was {old})");
        let audited = async {
            self.record(
                AuditScope::Org(org.clone()),
                actor.into(),
                AuditAction::TeamAccessRemoved,
                org_note,
            )
            .await?;
            self.record(
                repo,
                actor.into(),
                AuditAction::TeamAccessRemoved,
                repo_note,
            )
            .await
        }
        .await;
        self.unassign_team_on(&org, slug, repo, actor.into()).await;
        audited
    }
}
