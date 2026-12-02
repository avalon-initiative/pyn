CREATE INDEX rate_limits_resets_at_idx ON rate_limits (resets_at);
CREATE INDEX webauthn_challenges_expires_at_idx ON webauthn_challenges (expires_at);
CREATE INDEX email_verifications_expires_at_idx ON email_verifications (expires_at);
CREATE INDEX users_pending_created_at_idx ON users (created_at) WHERE signup = 'pending_verification';
