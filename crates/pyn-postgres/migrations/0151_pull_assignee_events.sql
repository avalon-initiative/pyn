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
    at                 timestamptz NOT NULL,
    subject            text        NOT NULL,
    subject_account_id text,
    FOREIGN KEY (repo, number) REFERENCES pull_requests (repo, number) ON DELETE CASCADE
);

CREATE INDEX pull_assignee_events_pull_idx ON pull_assignee_events (repo, number, id);
