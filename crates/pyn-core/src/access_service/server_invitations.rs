//! Server invitations and administrator-made accounts: how a person gets onto an invite-only server.

use super::*;
use crate::email::invitation_message;

/// What an administrator asks for when inviting a person to the server.
#[derive(Debug, Clone, Default)]
pub struct NewServerInvitation {
    /// Where to send the code when a mailer is configured.
    pub email: Option<String>,
    /// Days the code works; the default when none.
    pub days: Option<i64>,
    pub grant: Option<InvitationGrant>,
}

/// A created invitation with its code, which is shown once.
#[derive(Debug, Clone)]
pub struct CreatedServerInvitation {
    pub invitation: ServerInvitation,
    pub code: String,
    /// The message was handed to a configured mailer.
    pub emailed: bool,
}

impl AccessService {
    pub(super) async fn check_server_invitation(&self, code: &str) -> Result<ServerInvitation> {
        let bad = |why: &str| PynError::InvalidInvite(why.to_string());
        let (id, secret) =
            server_invite::parse(code).ok_or_else(|| bad("the code is not valid"))?;
        let record = self
            .store
            .get_server_invitation(&id)
            .await?
            .ok_or_else(|| bad("the code is not valid"))?;
        let presented = token::hash_secret(secret);
        let shown = record.shown_secret_hash.as_deref();
        if !token::hashes_match(&record.secret_hash, &presented)
            && !shown.is_some_and(|h| token::hashes_match(h, &presented))
        {
            return Err(bad("the code is not valid"));
        }
        if record.revoked_at.is_some() {
            return Err(bad("it has been revoked"));
        }
        if record.used_at.is_some() {
            return Err(bad("it has already been used"));
        }
        if record.expires_at <= self.clock.now() {
            return Err(bad("it has expired"));
        }
        match &record.grant {
            Some(InvitationGrant::Repository { repo, .. }) => {
                self.ensure_repo_writable(repo).await?
            }
            Some(InvitationGrant::Organization { org, .. }) => {
                if self.is_org_of_id(org, record.org_id.as_ref()).await? {
                    self.ensure_owner_writable(org).await?;
                }
            }
            None => {}
        }
        Ok(record)
    }

    /// The address `code` proves its bearer reads: only the code that was mailed there does.
    pub(super) fn mailbox_proven_by<'a>(
        record: &'a ServerInvitation,
        code: Option<&str>,
    ) -> Option<&'a str> {
        let (_, secret) = server_invite::parse(code?)?;
        let mailed = record.shown_secret_hash.is_some()
            && token::hashes_match(&record.secret_hash, &token::hash_secret(secret));
        mailed.then_some(record.email.as_deref()).flatten()
    }

    /// Whether `org` is still the organization `org_id` names, not a later one that took the name.
    async fn is_org_of_id(&self, org: &UserId, org_id: Option<&AccountId>) -> Result<bool> {
        let account = self.store.account(org).await?;
        Ok(account.is_some_and(|a| a.kind == AccountKind::Org && Some(&a.id) == org_id))
    }

    /// Refuses an organization grant a new account could not take, before the account is created or the code is used:
    /// a full organization, or an owner role under a server default of 0 (a new account owns nothing).
    pub(super) async fn check_server_grant_fits(
        &self,
        invitation: &ServerInvitation,
    ) -> Result<()> {
        let Some(InvitationGrant::Organization { org, role }) = &invitation.grant else {
            return Ok(());
        };
        if !self.is_org_of_id(org, invitation.org_id.as_ref()).await? {
            return Ok(());
        }
        if *role == OrgRole::Owner
            && let Some(limit @ 0) = self.config.default_limits.owned_orgs
        {
            return Err(PynError::OwnedOrgLimitReached {
                user: "a new account".into(),
                limit,
            });
        }
        if let Some(limit) = self.effective_limits(org).await?.members
            && self.member_count(org).await? >= limit
        {
            let full = Err(PynError::MemberLimitReached {
                org: org.to_string(),
                limit,
                pending: 0,
            });
            return self.limit_result(org, full, self.clock.now()).await;
        }
        Ok(())
    }

    /// Gives the account an invitation just created its role, and records the use with any role it could not get.
    pub(super) async fn accept_server_invitation(
        &self,
        invitation: &ServerInvitation,
        user: &UserId,
    ) -> Result<()> {
        let skipped = match &invitation.grant {
            Some(InvitationGrant::Repository { repo, role }) => {
                let detail = format!("{user} registered as {role}");
                self.grant_new_account(repo, user, *role, user.into(), detail)
                    .await
            }
            Some(InvitationGrant::Organization { org, role }) => {
                let org_id = invitation.org_id.as_ref();
                self.join_new_account(org, org_id, user, *role).await
            }
            None => Ok(None),
        };
        let note = skipped.as_ref().ok().cloned().flatten().unwrap_or_default();
        self.record_server(
            user.into(),
            AuditAction::ServerInvitationUsed,
            format!("{user} registered with invitation {}{note}", invitation.id),
        )
        .await?;
        skipped.map(|_| ())
    }

    /// Gives an account that was just created its role in `repo` and logs it there. The account cannot be taken back,
    /// so a repository deleted meanwhile is not an error: the answer is the note of what was skipped.
    pub(super) async fn grant_new_account(
        &self,
        repo: &RepoId,
        user: &UserId,
        role: Role,
        actor: Actor<'_>,
        detail: String,
    ) -> Result<Option<String>> {
        match self
            .grant_role(repo, user, role, actor.user, detail.clone())
            .await
        {
            Err(PynError::RepoNotFound(_)) => {
                return Ok(Some(format!(
                    "; role {role} in repository {repo} skipped: the repository is deleted"
                )));
            }
            other => other?,
        }
        self.record(repo, actor, AuditAction::MemberAdded, detail)
            .await?;
        Ok(None)
    }

    /// `grant_new_account` for an organization, which may be deleted or full by now.
    async fn join_new_account(
        &self,
        org: &UserId,
        org_id: Option<&AccountId>,
        user: &UserId,
        role: OrgRole,
    ) -> Result<Option<String>> {
        let skipped = |why| {
            Ok(Some(format!(
                "; role {role} in organization {org} skipped: {why}"
            )))
        };
        let deleted = "the organization is deleted";
        let Some(org_id) = org_id else {
            return skipped(deleted);
        };
        if !self.is_org_of_id(org, Some(org_id)).await? {
            return skipped(deleted);
        }
        let max_members = self.effective_limits(org).await?.members;
        let max_owned = self.owned_org_cap(user).await?;
        let result = self
            .store
            .join_org_of_id(org, org_id, user, role, max_members, max_owned)
            .await;
        match self.limit_result(org, result, self.clock.now()).await {
            Ok(Some(_)) => {}
            Ok(None) => return skipped(deleted),
            Err(PynError::MemberLimitReached { .. }) => return skipped("the organization is full"),
            Err(PynError::OwnedOrgLimitReached { .. }) => {
                return skipped("the account may own no more organizations");
            }
            Err(_) if !self.is_org(org).await? => return skipped(deleted),
            Err(e) => return Err(e),
        }
        self.record(
            AuditScope::Org(org.clone()),
            user.into(),
            AuditAction::OrgMemberAdded,
            format!("{user} joined as {role} by server invitation"),
        )
        .await?;
        Ok(None)
    }

    /// Creates a one-time invitation to the server. The code is returned once and not stored. One into an organization
    /// needs a free seat there, pending invitations counted. Server administrators only.
    pub async fn create_server_invitation(
        &self,
        actor: &Identity,
        request: NewServerInvitation,
    ) -> Result<CreatedServerInvitation> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let days = request.days.unwrap_or(DEFAULT_SERVER_INVITE_DAYS);
        if !(1..=MAX_SERVER_INVITE_DAYS).contains(&days) {
            return Err(PynError::InvalidRequest(format!(
                "an invitation is valid for 1 to {MAX_SERVER_INVITE_DAYS} days"
            )));
        }
        let email = request
            .email
            .as_deref()
            .map(account::normalize_email)
            .transpose()?;
        if let Some(email) = &email {
            self.ensure_email_accepted(email)?;
        }
        let mut org_id = None;
        match &request.grant {
            Some(InvitationGrant::Repository { repo, .. }) => {
                self.ensure_repo_writable(repo).await?;
                if let Some(registry) = &self.registry
                    && registry.get_repo(repo).await?.is_none()
                {
                    return Err(PynError::RepoNotFound(repo.to_string()));
                }
                if self.is_org_repo(repo).await? {
                    return Err(PynError::InvalidRequest(
                        "an organization's repository cannot be granted by invitation; invite into the organization instead".into(),
                    ));
                }
            }
            Some(InvitationGrant::Organization { org, .. }) => {
                org_id = Some(self.org(org).await?.id);
                self.ensure_owner_writable(org).await?;
            }
            None => {}
        }
        let sends = email.is_some() && self.email.kind() != MailerKind::None;
        if let (true, Some(email)) = (sends, &email) {
            self.count_limited(
                &format!("mail:{}", bounded_key(email)),
                self.config.limits.mail_per_email,
                MAIL_WINDOW,
            )
            .await?;
        }
        let (id, code, code_hash) = server_invite::generate()?;
        // A logged message reaches the server log, not the mailbox, so it proves nothing.
        let mailed = if sends && self.email.delivers() {
            Some(server_invite::second_code(&id)?)
        } else {
            None
        };
        // The mailed hash goes in `secret_hash`, so the mailed code also works on the release before this one.
        let (mail_code, secret_hash, shown_secret_hash) = match mailed {
            Some((mail_code, mail_hash)) => (Some(mail_code), mail_hash, Some(code_hash)),
            None => (None, code_hash, None),
        };
        let now = self.clock.now();
        let invitation = ServerInvitation {
            id,
            secret_hash,
            email: email.clone(),
            shown_secret_hash,
            grant: request.grant,
            org_id,
            created_by: actor.user.clone(),
            created_at: now,
            expires_at: now + Duration::days(days),
            used_at: None,
            used_by: None,
            revoked_at: None,
        };
        if let Some(InvitationGrant::Organization { org, .. }) = &invitation.grant {
            let max_members = self.effective_limits(org).await?.members;
            let result = self
                .store
                .create_server_invitation(invitation.clone(), max_members)
                .await;
            self.limit_result(org, result, now).await?;
        } else {
            self.store
                .create_server_invitation(invitation.clone(), None)
                .await?;
        }
        let detail = match &invitation.grant {
            None => format!("invitation {}", invitation.id),
            Some(InvitationGrant::Repository { repo, role }) => format!(
                "invitation {} with role {role} in repository {repo}",
                invitation.id
            ),
            Some(InvitationGrant::Organization { org, role }) => format!(
                "invitation {} with role {role} in organization {org}",
                invitation.id
            ),
        };
        let detail = AuditDetail::from(detail).time("expires_at", invitation.expires_at);
        self.record_server(actor.into(), AuditAction::ServerInvitationCreated, detail)
            .await?;
        let emailed = match (sends, &email) {
            (true, Some(email)) => {
                let sent = mail_code.as_deref().unwrap_or(&code);
                self.deliver(invitation_message(email, sent, &self.public_url(), days))
                    .await
            }
            _ => false,
        };
        Ok(CreatedServerInvitation {
            invitation,
            code,
            emailed,
        })
    }

    /// Every server invitation, newest first, never with a code. Server administrators only.
    pub async fn list_server_invitations(&self, actor: &Identity) -> Result<Vec<ServerInvitation>> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        self.store.list_server_invitations().await
    }

    /// Revokes an invitation that is unused, or held by a sign-up still verifying its address. Server administrators only.
    pub async fn revoke_server_invitation(&self, actor: &Identity, id: &InviteId) -> Result<()> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let not_found = || PynError::ServerInvitationNotFound(id.to_string());
        let invitation = self
            .store
            .get_server_invitation(id)
            .await?
            .ok_or_else(not_found)?;
        if invitation.used_at.is_some() && !self.held_by_pending(&invitation).await? {
            return Err(PynError::InvalidRequest(
                "that invitation has already been used".into(),
            ));
        }
        if !self
            .store
            .revoke_server_invitation(id, self.clock.now())
            .await?
        {
            return Err(not_found());
        }
        self.record_server(
            actor.into(),
            AuditAction::ServerInvitationRevoked,
            format!("invitation {id}"),
        )
        .await
    }

    /// Whether the code is held by the sign-up that consumed it, which can still give it back.
    async fn held_by_pending(&self, invitation: &ServerInvitation) -> Result<bool> {
        let Some(user) = &invitation.used_by else {
            return Ok(false);
        };
        let account = self.store.account(user).await?;
        Ok(account.is_some_and(|a| {
            a.signup == SignupStage::PendingVerification && Some(a.created_at) == invitation.used_at
        }))
    }

    /// Creates an active account with a one-time password the person must replace at first sign-in.
    /// Server administrators only.
    pub async fn admin_add_account(
        &self,
        actor: &Identity,
        username: &str,
        password: &str,
    ) -> Result<AccountRecord> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let user = account::validate_username(username)?;
        account::validate_password(password)?;
        self.ensure_name_free(&user).await?;
        let password_hash = self.passwords.hash(password).await?;
        let now = self.clock.now();
        let new = NewAccount {
            id: AccountId::generate(AccountKind::User)?,
            user: user.clone(),
            email: None,
            password_hash,
            signup: SignupStage::Complete,
            created_at: now,
        };
        let created = self.draft(DomainEvent::AccountCreated {
            user: user.clone(),
            user_id: new.id.clone(),
            pending_approval: false,
        })?;
        if !self
            .store
            .create_account_with_events(new, &[created])
            .await?
        {
            return Err(PynError::UserExists(user));
        }
        self.store.set_password_change_required(&user, true).await?;
        self.record_server(
            actor.into(),
            AuditAction::AccountAddedByAdmin,
            format!("{user} added with a one-time password"),
        )
        .await?;
        self.existing_account(&user).await
    }

    /// Sends a fresh confirmation link to an account still waiting on its address. Server administrators only.
    pub async fn admin_resend_confirmation(&self, actor: &Identity, user: &UserId) -> Result<()> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let account = self.existing_account(user).await?;
        if !self.config.require_email_verification {
            return Err(PynError::EmailVerificationOff);
        }
        if account.signup != SignupStage::PendingVerification {
            return Err(PynError::EmailAlreadyConfirmed);
        }
        let email = account
            .email
            .ok_or_else(|| PynError::InvalidRequest("that account has no email address".into()))?;
        self.count_limited(
            &format!("mail:{}", bounded_key(&email)),
            self.config.limits.mail_per_email,
            MAIL_WINDOW,
        )
        .await?;
        self.send_verification(user, &email).await?;
        self.record_server(
            actor.into(),
            AuditAction::AccountConfirmationResent,
            format!("confirmation resent to {user}"),
        )
        .await
    }

    /// Whether the account's password is a one-time one that must be replaced.
    pub async fn password_change_required(&self, user: &UserId) -> Result<bool> {
        self.store.password_change_required(user).await
    }
}
