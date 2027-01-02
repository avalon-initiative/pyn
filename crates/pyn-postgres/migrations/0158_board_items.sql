-- lock-ok: new tables; only repositories is locked, for its key
-- Issues on organization boards (pyn#3060).
ALTER TABLE board_statuses ADD CONSTRAINT board_statuses_board_id_key UNIQUE (board_id, id);

CREATE TABLE board_items (
    board_id  bigint NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    repo      text   NOT NULL CONSTRAINT board_items_repo_fk REFERENCES repositories (id) ON DELETE CASCADE,
    kind      text   NOT NULL,
    number    bigint NOT NULL,
    status_id bigint,
    PRIMARY KEY (board_id, repo, kind, number),
    CONSTRAINT board_items_status_fk FOREIGN KEY (board_id, status_id) REFERENCES board_statuses (board_id, id)
);
CREATE INDEX board_items_item_idx ON board_items (repo, kind, number);
CREATE INDEX board_items_status_idx ON board_items (board_id, status_id);

-- No key to boards or repositories: the history outlives them. It goes with the organization through its
-- board_numbers row, so that no lock on users is needed here.
CREATE TABLE board_item_events (
    id                      bigserial   PRIMARY KEY,
    owner_account_id        text        NOT NULL CONSTRAINT board_item_events_owner_fk
        REFERENCES board_numbers (owner_account_id) ON DELETE CASCADE,
    board_id                bigint      NOT NULL,
    number                  bigint      NOT NULL,
    title                   text        NOT NULL,
    repo                    text        NOT NULL,
    item_kind               text        NOT NULL,
    item_number             bigint      NOT NULL,
    kind                    text        NOT NULL,
    actor                   text        NOT NULL,
    actor_account_id        text,
    acting_admin            text,
    acting_admin_account_id text,
    at                      timestamptz NOT NULL,
    status_id               bigint,
    status_name             text,
    from_id                 bigint,
    from_name               text
);
CREATE INDEX board_item_events_owner_idx ON board_item_events (owner_account_id, id);
CREATE INDEX board_item_events_actor_idx ON board_item_events (actor);
CREATE INDEX board_item_events_actor_account_idx ON board_item_events (actor_account_id);
CREATE INDEX board_item_events_admin_account_idx ON board_item_events (acting_admin_account_id);

-- The 0156 function, which now keeps these names too.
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
    RETURN OLD;
END $$;
