-- lock-ok: small tables; the key to repositories takes only a brief lock
-- A stable id for each milestone and a history that outlives it (pyn#2999).
-- First, so the lock on repositories is taken before any other is held.
CREATE TABLE milestone_events (
    id                      bigserial   PRIMARY KEY,
    repo                    text        NOT NULL CONSTRAINT milestone_events_repo_fk REFERENCES repositories (id) ON DELETE CASCADE,
    milestone_id            bigint      NOT NULL,
    scope                   text        NOT NULL,
    number                  bigint      NOT NULL,
    kind                    text        NOT NULL,
    actor                   text        NOT NULL,
    actor_account_id        text,
    acting_admin            text,
    acting_admin_account_id text,
    at                      timestamptz NOT NULL,
    title                   text        NOT NULL,
    due_on                  date,
    old_value               text,
    new_value               text
);
CREATE INDEX milestone_events_repo_idx ON milestone_events (repo, id);
CREATE INDEX milestone_events_actor_idx ON milestone_events (actor);
CREATE INDEX milestone_events_actor_account_idx ON milestone_events (actor_account_id);
CREATE INDEX milestone_events_admin_account_idx ON milestone_events (acting_admin_account_id);

ALTER TABLE milestones ADD COLUMN id bigserial;
ALTER TABLE milestones ADD CONSTRAINT milestones_id_key UNIQUE (id);

-- Membership names the id, so a milestone need not belong to the item's repository.
ALTER TABLE item_milestones ADD COLUMN milestone_id bigint REFERENCES milestones (id) ON DELETE CASCADE;
UPDATE item_milestones s SET milestone_id = m.id FROM milestones m WHERE m.repo = s.repo AND m.number = s.milestone;
ALTER TABLE item_milestones ALTER COLUMN milestone_id SET NOT NULL;
ALTER TABLE item_milestones DROP COLUMN milestone;
CREATE INDEX item_milestones_milestone_idx ON item_milestones (milestone_id);

ALTER TABLE issue_events ADD COLUMN milestone_id bigint, ADD COLUMN milestone_scope text;
UPDATE issue_events e SET milestone_id = m.id, milestone_scope = 'repository' FROM milestones m
 WHERE e.kind IN ('milestoned', 'demilestoned') AND m.repo = e.repo AND m.title = COALESCE(e.new_value, e.old_value);

-- The 0152 function, which now keeps these names too.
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
    RETURN OLD;
END $$;
