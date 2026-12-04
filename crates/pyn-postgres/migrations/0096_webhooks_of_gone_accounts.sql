-- Disables webhooks whose creator is disabled, scheduled for deletion or purged. A name taken again after a purge
-- belongs to an account younger than the webhook. '@' names are service credentials, not accounts.
UPDATE webhook_subscriptions s
   SET enabled = false, updated_at = now()
 WHERE s.enabled
   AND s.created_by NOT LIKE '@%'
   AND (EXISTS (SELECT 1 FROM account_deletions d WHERE d.user_id = s.created_by)
        OR NOT EXISTS (SELECT 1 FROM users u
                        WHERE u.id = s.created_by AND u.kind = 'user' AND u.disabled_at IS NULL
                          AND u.created_at <= s.created_at));
