-- lock-ok: a new table; only repositories is locked, for its key
-- Teams assigned to issues (pyn#2962). Apart from item_assignees, whose rows the previous release reads as people.
-- No key to teams: a closed issue keeps a deleted team, so the slug and name are stored.
CREATE TABLE item_team_assignees (
    id      bigserial PRIMARY KEY,
    repo    text      NOT NULL CONSTRAINT item_team_assignees_repo_fk
        REFERENCES repositories (id) ON DELETE CASCADE,
    kind    text      NOT NULL,
    number  bigint    NOT NULL,
    team_id text      NOT NULL,
    slug    text      NOT NULL,
    name    text      NOT NULL
);
CREATE UNIQUE INDEX item_team_assignees_item_idx ON item_team_assignees (repo, kind, number, team_id);
CREATE INDEX item_team_assignees_team_idx ON item_team_assignees (team_id);
