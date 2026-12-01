-- An administrator's restriction on one repository (docs/concepts/access.md): disabled or read_only, with its reason and time.
ALTER TABLE repositories
    ADD COLUMN restriction text CHECK (restriction IN ('disabled', 'read_only')),
    ADD COLUMN restriction_reason text,
    ADD COLUMN restricted_at timestamptz,
    ADD CONSTRAINT repositories_restriction_complete
        CHECK ((restriction IS NULL) = (restriction_reason IS NULL) AND (restriction IS NULL) = (restricted_at IS NULL));
