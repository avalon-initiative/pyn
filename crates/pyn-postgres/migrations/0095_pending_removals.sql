-- Object-store removals to carry out or repeat until they succeed.
CREATE TABLE pending_removals (
    kind         text        NOT NULL CHECK (kind IN ('repo', 'avatars')),
    owner_id     text        NOT NULL,
    repo_id      text        NOT NULL,
    queued_at    timestamptz NOT NULL,
    attempted_at timestamptz,
    PRIMARY KEY (kind, owner_id, repo_id)
);
