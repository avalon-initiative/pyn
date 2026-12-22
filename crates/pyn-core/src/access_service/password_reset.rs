//! Resetting a forgotten password with a single-use link sent to a verified address.

use super::*;
use crate::email::{password_reset_done_message, password_reset_message};

impl AccessService {
    /// Whether a reset can be asked for: switched on, a mailer that sends, and password sign-in for everyone.
    pub fn password_reset_available(&self) -> bool {
        self.config.password_reset
            && self.email.kind() != MailerKind::None
            && self.config.external.password_sign_in
    }

    /// Mails a reset link to the verified address of the account named by `who` (a user name or an address).
    /// Succeeds the same way whether or not an account matched; only rate limits and an off switch differ.
    pub async fn request_password_reset(&self, who: &str, client: Option<&str>) -> Result<()> {
        if !self.password_reset_available() {
            return Err(PynError::PasswordResetOff);
        }
        let key = bounded_key(&account::normalize_name(who).to_lowercase());
        let limits = &self.config.limits;
        if let Some(client) = client {
            self.count_limited(
                &format!("reset:client:{}", bounded_key(client)),
                limits.sign_in_per_client,
                SIGN_IN_WINDOW,
            )
            .await?;
        }
        self.count_limited(
            &format!("reset:account:{key}"),
            limits.sign_in_per_account,
            SIGN_IN_WINDOW,
        )
        .await?;
        let Some((user, address)) = self.reset_target(who).await? else {
            return Ok(());
        };
        let mail_allowed = self
            .count_limited(
                &format!("mail:{}", bounded_key(&address)),
                limits.mail_per_email,
                MAIL_WINDOW,
            )
            .await
            .is_ok();
        if !mail_allowed {
            return Ok(());
        }
        let (raw, token_hash) = verification::generate()?;
        self.store
            .put_password_reset(VerificationRecord {
                token_hash,
                user: user.clone(),
                email: address.clone(),
                expires_at: self.clock.now() + self.config.password_reset_ttl,
            })
            .await?;
        let link = format!(
            "{}/reset-password?token={raw}",
            self.public_url().trim_end_matches('/')
        );
        self.deliver(password_reset_message(
            &address,
            user.as_str(),
            &link,
            self.config.password_reset_ttl.num_minutes(),
        ))
        .await;
        self.record_server(
            (&user).into(),
            AuditAction::PasswordResetRequested,
            format!("a password reset link was sent to {address}"),
        )
        .await
    }

    /// The active password account and its verified address that `who` names, if any.
    async fn reset_target(&self, who: &str) -> Result<Option<(UserId, String)>> {
        let user = if who.contains('@') {
            let Ok(address) = account::normalize_email(who) else {
                return Ok(None);
            };
            match self.store.verified_email_owner(&address).await? {
                Some(user) => user,
                None => return Ok(None),
            }
        } else {
            UserId::new(account::normalize_name(who))
        };
        let Some(record) = self.store.account(&user).await? else {
            return Ok(None);
        };
        if record.kind != AccountKind::User
            || record.status() != AccountStatus::Active
            || self.store.password_hash(&user).await?.is_none()
        {
            return Ok(None);
        }
        let address = self
            .store
            .account_emails(&user)
            .await?
            .into_iter()
            .find(|e| e.verified_at.is_some())
            .map(|e| e.address);
        Ok(address.map(|a| (user, a)))
    }

    /// Sets a new password from the link's token and ends every session and sign-in token. Two-factor stays in
    /// force and no session is started: the person signs in again.
    pub async fn reset_password(
        &self,
        raw_token: &str,
        new: &str,
        client: Option<&str>,
    ) -> Result<()> {
        if !self.password_reset_available() {
            return Err(PynError::PasswordResetOff);
        }
        if let Some(client) = client {
            self.count_limited(
                &format!("reset-use:client:{}", bounded_key(client)),
                self.config.limits.sign_in_per_client,
                SIGN_IN_WINDOW,
            )
            .await?;
        }
        account::validate_password(new)?;
        let bad = |why: &str| PynError::InvalidPasswordReset(why.to_string());
        let record = self
            .store
            .take_password_reset(&verification::hash(raw_token))
            .await?
            .ok_or_else(|| bad("the link is not valid or has already been used"))?;
        if record.expires_at <= self.clock.now() {
            return Err(bad("the link has expired; ask for a new one"));
        }
        let user = record.user;
        let usable = match self.store.account(&user).await? {
            Some(a) => a.kind == AccountKind::User && a.status() == AccountStatus::Active,
            None => false,
        };
        let still_verified = self
            .store
            .account_emails(&user)
            .await?
            .iter()
            .any(|e| e.address == record.email && e.verified_at.is_some());
        if !usable || !still_verified {
            return Err(bad("the link is not valid or has already been used"));
        }
        let hash = self.passwords.hash(new).await?;
        self.store.set_password_hash(&user, &hash).await?;
        self.store
            .set_password_change_required(&user, false)
            .await?;
        self.store
            .revoke_sign_in_tokens(&user, self.clock.now())
            .await?;
        self.store.delete_sessions_of(&user).await?;
        self.record_server(
            (&user).into(),
            AuditAction::PasswordReset,
            format!(
                "{user} reset the password with a link sent to {}",
                record.email
            ),
        )
        .await?;
        self.deliver(password_reset_done_message(&record.email, user.as_str()))
            .await;
        Ok(())
    }
}
