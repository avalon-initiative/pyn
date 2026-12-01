-- A resource owner is a named group of owners sharing one storage budget. An owner with no row in
-- resource_owner_members is in a group of its own, so a server that creates none behaves as before.
CREATE TABLE resource_owners (
    id                text        PRIMARY KEY,
    name              text        NOT NULL UNIQUE CHECK (name = lower(name)),
    max_storage_bytes bigint      CHECK (max_storage_bytes IS NULL OR max_storage_bytes >= 0),
    created_at        timestamptz NOT NULL
);

CREATE TABLE resource_owner_members (
    owner          text PRIMARY KEY REFERENCES users (id) ON UPDATE CASCADE ON DELETE CASCADE,
    resource_owner text NOT NULL REFERENCES resource_owners (id) ON DELETE RESTRICT
);

CREATE INDEX resource_owner_members_group_idx ON resource_owner_members (resource_owner);
