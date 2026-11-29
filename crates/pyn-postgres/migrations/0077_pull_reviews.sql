-- Pull request reviews, line comment threads, review requests and the repository's review rule (issue #1555). Like
-- pull_requests, repo has no foreign key; the rows go with the repository (delete_repo_with_events).
ALTER TABLE pull_events DROP CONSTRAINT pull_events_kind_check;
ALTER TABLE pull_events ADD CONSTRAINT pull_events_kind_check CHECK (kind IN (
    'comment', 'merged', 'closed', 'reopened', 'reviewed', 'review_dismissed', 'review_requested',
    'review_request_removed'));
ALTER TABLE pull_events ADD COLUMN review bigint;
ALTER TABLE pull_events ADD COLUMN review_state text;
ALTER TABLE pull_events ADD COLUMN subject text;

CREATE TABLE pull_reviews (
    id                bigserial   PRIMARY KEY,
    repo              text        NOT NULL,
    number            bigint      NOT NULL,
    reviewer          text        NOT NULL,
    state             text        NOT NULL CHECK (state IN ('comment', 'approve', 'request_changes')),
    body              text        NOT NULL,
    commit_id         text        NOT NULL,
    submitted_at      timestamptz NOT NULL,
    dismissed_by      text,
    dismissed_at      timestamptz,
    dismissed_message text
);

CREATE INDEX pull_reviews_pull_idx ON pull_reviews (repo, number, id);

CREATE TABLE pull_threads (
    id          bigserial   PRIMARY KEY,
    repo        text        NOT NULL,
    number      bigint      NOT NULL,
    path        text        NOT NULL,
    side        text        NOT NULL CHECK (side IN ('left', 'right')),
    line        integer     NOT NULL CHECK (line > 0),
    commit_id   text        NOT NULL,
    content     text        NOT NULL,
    author      text        NOT NULL,
    created_at  timestamptz NOT NULL,
    resolved_by text,
    resolved_at timestamptz
);

CREATE INDEX pull_threads_pull_idx ON pull_threads (repo, number, id);

CREATE TABLE pull_thread_comments (
    id         bigserial   PRIMARY KEY,
    repo       text        NOT NULL,
    thread     bigint      NOT NULL REFERENCES pull_threads (id) ON DELETE CASCADE,
    author     text        NOT NULL,
    body       text        NOT NULL,
    created_at timestamptz NOT NULL,
    review     bigint
);

CREATE INDEX pull_thread_comments_thread_idx ON pull_thread_comments (thread, id);

CREATE TABLE pull_review_requests (
    seq          bigserial,
    repo         text        NOT NULL,
    number       bigint      NOT NULL,
    reviewer     text        NOT NULL,
    requested_by text        NOT NULL,
    requested_at timestamptz NOT NULL,
    PRIMARY KEY (repo, number, reviewer)
);

CREATE TABLE pull_review_rules (
    repo                       text    PRIMARY KEY,
    required_approvals         integer NOT NULL CHECK (required_approvals >= 0),
    dismiss_stale_approvals    boolean NOT NULL,
    block_on_requested_changes boolean NOT NULL
);
