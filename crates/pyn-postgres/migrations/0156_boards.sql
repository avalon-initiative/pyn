-- lock-ok: new tables; the keys to users and teams take only a brief lock
-- Organization boards and the statuses their teams define (pyn#3000).
-- This table first, so the lock on users is taken before any other is held.
-- The last board number each organization gave.
CREATE TABLE board_numbers (
    owner_account_id text   PRIMARY KEY CONSTRAINT board_numbers_owner_account_fk
        REFERENCES users (account_id) ON DELETE CASCADE,
    last             bigint NOT NULL
);

CREATE TABLE boards (
    id               bigserial   PRIMARY KEY,
    owner_account_id text        NOT NULL CONSTRAINT boards_owner_account_fk
        REFERENCES users (account_id) ON DELETE CASCADE,
    number           bigint      NOT NULL,
    title            text        NOT NULL,
    description      text        NOT NULL,
    scope            text        NOT NULL,
    created_at       timestamptz NOT NULL,
    updated_at       timestamptz NOT NULL
);
CREATE UNIQUE INDEX boards_number_idx ON boards (owner_account_id, number);

-- A deleted team leaves no row here; its board keeps the scope 'teams'.
CREATE TABLE board_teams (
    board_id bigint NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    team_id  text   NOT NULL CONSTRAINT board_teams_team_fk REFERENCES teams (team_id) ON DELETE CASCADE,
    role     text   NOT NULL,
    PRIMARY KEY (board_id, team_id)
);
CREATE INDEX board_teams_team_idx ON board_teams (team_id);

CREATE TABLE board_statuses (
    id       bigserial PRIMARY KEY,
    board_id bigint    NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    name     text      NOT NULL,
    position integer   NOT NULL
);
CREATE UNIQUE INDEX board_statuses_name_idx ON board_statuses (board_id, lower(name));

-- No key to boards: the history outlives them.
CREATE TABLE board_events (
    id                      bigserial   PRIMARY KEY,
    owner_account_id        text        NOT NULL CONSTRAINT board_events_owner_account_fk
        REFERENCES users (account_id) ON DELETE CASCADE,
    board_id                bigint      NOT NULL,
    number                  bigint      NOT NULL,
    kind                    text        NOT NULL,
    actor                   text        NOT NULL,
    actor_account_id        text,
    acting_admin            text,
    acting_admin_account_id text,
    at                      timestamptz NOT NULL,
    title                   text        NOT NULL,
    status_id               bigint,
    status_name             text,
    old_value               text,
    new_value               text,
    moved_to_id             bigint,
    moved_to_name           text,
    -- One `id<TAB>name` line per status, after a reorder.
    status_order            text
);
CREATE INDEX board_events_owner_idx ON board_events (owner_account_id, id);
CREATE INDEX board_events_actor_idx ON board_events (actor);
CREATE INDEX board_events_actor_account_idx ON board_events (actor_account_id);
CREATE INDEX board_events_admin_account_idx ON board_events (acting_admin_account_id);

-- The 0153 function, which now keeps these names too.
CREATE OR REPLACE FUNCTION keep_issue_people_names() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE issues SET author = OLD.id WHERE author_account_id = OLD.account_id;
    UPDATE issues SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    UPDATE issues SET closed_by = OLD.id WHERE closed_by_account_id = OLD.account_id;
    UPDATE issue_comments SET author = OLD.id WHERE author_account_id = OLD.account_id;
    UPDATE issue_comments SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    UPDATE issue_events SET actor = OLD.id WHERE actor_account_id = OLD.account_id;
    UPDATE issue_events SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    UPDATE issue_events SET subject = OLD.id WHERE subject_account_id = OLD.account_id;
    UPDATE item_assignees SET name = OLD.id WHERE account_id = OLD.account_id;
    UPDATE pull_assignee_events SET actor = OLD.id WHERE actor_account_id = OLD.account_id;
    UPDATE pull_assignee_events SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    UPDATE pull_assignee_events SET subject = OLD.id WHERE subject_account_id = OLD.account_id;
    UPDATE milestone_events SET actor = OLD.id WHERE actor_account_id = OLD.account_id;
    UPDATE milestone_events SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    UPDATE board_events SET actor = OLD.id WHERE actor_account_id = OLD.account_id;
    UPDATE board_events SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    RETURN OLD;
END $$;
