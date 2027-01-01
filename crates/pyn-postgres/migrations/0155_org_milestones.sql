-- lock-ok: small tables of a feature no release has yet
-- Milestones owned by an organization's account, beside a repository's own (pyn#1372).
ALTER TABLE milestones DROP CONSTRAINT milestones_pkey;
ALTER TABLE milestones ADD CONSTRAINT milestones_pkey PRIMARY KEY (id);
ALTER TABLE milestones ALTER COLUMN repo DROP NOT NULL;
ALTER TABLE milestones ADD COLUMN org_account_id text;
ALTER TABLE milestones ADD CONSTRAINT milestones_one_owner CHECK ((repo IS NULL) <> (org_account_id IS NULL));
CREATE UNIQUE INDEX milestones_number_idx ON milestones (repo, number);
CREATE UNIQUE INDEX milestones_org_number_idx ON milestones (org_account_id, number);
CREATE UNIQUE INDEX milestones_org_title_idx ON milestones (org_account_id, lower(title));

ALTER TABLE milestone_events ALTER COLUMN repo DROP NOT NULL;
ALTER TABLE milestone_events ADD COLUMN org_account_id text;
ALTER TABLE milestone_events ADD CONSTRAINT milestone_events_one_owner CHECK ((repo IS NULL) <> (org_account_id IS NULL));
CREATE INDEX milestone_events_org_idx ON milestone_events (org_account_id, id);

-- The last milestone number each organization gave.
CREATE TABLE org_milestone_numbers (
    org_account_id text   PRIMARY KEY,
    last           bigint NOT NULL
);
