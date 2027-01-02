-- lock-ok: new tables; the keys to users and boards take only a brief lock
-- Sprints on a board and their history (pyn#3068). Nothing the release before reads changes.
-- No key to boards: the history outlives them. This table first, so the lock on users is taken before any other is held.
CREATE TABLE sprint_events (
    id                      bigserial   PRIMARY KEY,
    owner_account_id        text        NOT NULL CONSTRAINT sprint_events_owner_account_fk
        REFERENCES users (account_id) ON DELETE CASCADE,
    board_id                bigint      NOT NULL,
    board_number            bigint      NOT NULL,
    sprint_id               bigint      NOT NULL,
    number                  bigint      NOT NULL,
    kind                    text        NOT NULL,
    actor                   text        NOT NULL,
    actor_account_id        text,
    acting_admin            text,
    acting_admin_account_id text,
    at                      timestamptz NOT NULL,
    title                   text        NOT NULL,
    old_value               text,
    new_value               text
);
CREATE INDEX sprint_events_owner_idx ON sprint_events (owner_account_id, id);
CREATE INDEX sprint_events_actor_idx ON sprint_events (actor);
CREATE INDEX sprint_events_actor_account_idx ON sprint_events (actor_account_id);
CREATE INDEX sprint_events_admin_account_idx ON sprint_events (acting_admin_account_id);

-- The last sprint number each board gave.
CREATE TABLE sprint_numbers (
    board_id bigint PRIMARY KEY REFERENCES boards (id) ON DELETE CASCADE,
    last     bigint NOT NULL
);

CREATE TABLE sprints (
    id           bigserial   PRIMARY KEY,
    board_id     bigint      NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    number       bigint      NOT NULL,
    title        text        NOT NULL,
    starts_on    date        NOT NULL,
    ends_on      date        NOT NULL,
    started_at   timestamptz,
    completed_at timestamptz,
    created_at   timestamptz NOT NULL,
    updated_at   timestamptz NOT NULL,
    UNIQUE (board_id, id),
    UNIQUE (board_id, number)
);
-- One running sprint per board.
CREATE UNIQUE INDEX sprints_running_idx ON sprints (board_id)
    WHERE started_at IS NOT NULL AND completed_at IS NULL;

-- The 0158 function, which now keeps these names too.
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
    UPDATE board_item_events SET actor = OLD.id WHERE actor_account_id = OLD.account_id;
    UPDATE board_item_events SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    UPDATE sprint_events SET actor = OLD.id WHERE actor_account_id = OLD.account_id;
    UPDATE sprint_events SET acting_admin = OLD.id WHERE acting_admin_account_id = OLD.account_id;
    RETURN OLD;
END $$;
