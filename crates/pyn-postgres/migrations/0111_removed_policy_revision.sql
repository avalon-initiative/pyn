-- A removed policy is settled by the revision that removed it, so a policy file committed before the step finishes does
-- not lose it (pyn#2411).
ALTER TABLE removed_policies ADD COLUMN revision bigint;

UPDATE removed_policies p
SET revision = (
    SELECT max(r.id) FROM revisions r WHERE r.repo = p.repo AND r.path = '.pyn/pyn.toml' AND r.deleted
);

DELETE FROM removed_policies WHERE revision IS NULL;
ALTER TABLE removed_policies ALTER COLUMN revision SET NOT NULL;
