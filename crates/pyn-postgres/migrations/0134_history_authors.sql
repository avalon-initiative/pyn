-- Who pushed a branch's head and its ancestors, recorded when the branch's authors are asked for, so a later walk stops
-- there (pyn#2742). Derived from the commits.
CREATE TABLE IF NOT EXISTS history_authors (
    repo      text   NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    branch    text   NOT NULL,
    commit_id text   NOT NULL,
    authors   text[] NOT NULL,
    PRIMARY KEY (repo, branch)
);
CREATE INDEX IF NOT EXISTS history_authors_commit ON history_authors (repo, commit_id);
