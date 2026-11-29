-- A repository's base role, held by every member of the organization that owns it; no row is no base role.
CREATE TABLE repo_base_roles (
    repo text PRIMARY KEY,
    org  text NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role text NOT NULL
);

CREATE INDEX repo_base_roles_org_idx ON repo_base_roles (org);

-- The base role an organization's new repositories start with; NULL is none.
ALTER TABLE org_settings ADD COLUMN base_role text;
