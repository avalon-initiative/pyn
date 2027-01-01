-- Who was assigned to or taken off a pull request. Not in pull_events: the previous release refuses kinds it does not
-- know. Ids share pull_events' sequence, so the two read as one timeline; rows go with their pull request.
CREATE TABLE pull_assignee_events (
    id                 bigint      PRIMARY KEY DEFAULT nextval('pull_events_id_seq'),
    repo               text        NOT NULL,
    number             bigint      NOT NULL,
    kind               text        NOT NULL,
    actor              text        NOT NULL,
    actor_account_id   text,
    acting_admin       text,
    acting_admin_account_id text,
    at                 timestamptz NOT NULL,
    subject            text        NOT NULL,
    subject_account_id text,
    FOREIGN KEY (repo, number) REFERENCES pull_requests (repo, number) ON DELETE CASCADE
);

CREATE INDEX pull_assignee_events_pull_idx ON pull_assignee_events (repo, number, id);
CREATE INDEX pull_assignee_events_actor_idx ON pull_assignee_events (actor);
CREATE INDEX pull_assignee_events_subject_idx ON pull_assignee_events (subject);
CREATE INDEX pull_assignee_events_actor_account_idx ON pull_assignee_events (actor_account_id);
CREATE INDEX pull_assignee_events_admin_account_idx ON pull_assignee_events (acting_admin_account_id);
CREATE INDEX pull_assignee_events_subject_account_idx ON pull_assignee_events (subject_account_id);

-- The 0140 function, which now keeps these names too.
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
    RETURN OLD;
END $$;
