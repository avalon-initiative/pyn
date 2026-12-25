-- Who pushed a commit and its ancestors, recorded the first time a history's authors are asked for, so a later walk
-- stops there (pyn#2742). Derived from the commits.
CREATE TABLE IF NOT EXISTS history_authors (
    repo      text   NOT NULL,
    commit_id text   NOT NULL,
    authors   text[] NOT NULL,
    PRIMARY KEY (repo, commit_id)
);
