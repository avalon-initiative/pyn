-- Organizations a user may own; NULL follows the server default.
ALTER TABLE owner_limits ADD COLUMN max_owned_orgs bigint CHECK (max_owned_orgs IS NULL OR max_owned_orgs >= 0);
