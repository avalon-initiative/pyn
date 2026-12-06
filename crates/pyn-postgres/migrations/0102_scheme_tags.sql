-- Names the algorithm behind each stored secret and credential digest (decision #1987); no stored value changes.
-- Existing rows get the scheme they were written under. Earlier releases insert without these columns, so each is
-- nullable or defaulted, and a null seal_scheme on an encrypted row reads as the current scheme.
ALTER TABLE webhook_secrets ADD COLUMN seal_scheme text;
UPDATE webhook_secrets SET seal_scheme = 'aes-256-gcm-v1' WHERE encrypted;

ALTER TABLE account_factors ADD COLUMN seal_scheme text;
UPDATE account_factors SET seal_scheme = 'aes-256-gcm-v1' WHERE encrypted;
ALTER TABLE account_factors ADD COLUMN algorithm text NOT NULL DEFAULT 'SHA1';

-- The digests stay the bare hex they always were; the scheme is a column, not a prefix, because earlier releases
-- compare the stored text.
ALTER TABLE tokens ADD COLUMN hash_scheme text NOT NULL DEFAULT 'sha256';
ALTER TABLE service_credentials ADD COLUMN hash_scheme text NOT NULL DEFAULT 'sha256';
ALTER TABLE sessions ADD COLUMN hash_scheme text NOT NULL DEFAULT 'sha256';
ALTER TABLE email_verifications ADD COLUMN hash_scheme text NOT NULL DEFAULT 'sha256';
ALTER TABLE recovery_codes ADD COLUMN hash_scheme text NOT NULL DEFAULT 'recovery-sha256-v1';
