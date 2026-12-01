-- The policy file's pointer kept per commit (pyn#1784), so the check every branch write makes inside its transaction
-- reads one row instead of walking the history: the revision of .pyn/pyn.toml at the commit, 0 for none, NULL while not
-- filled in. The server fills NULL rows at startup and a read walks the history for them.
ALTER TABLE commits ADD COLUMN policy_revision bigint;

-- Backfill, oldest commit first so a commit starts from its first parent's. Keep the statement identical to KEEP_POLICY
-- in crates/pyn-postgres/src/lib.rs.
DO $backfill$
DECLARE
    c record;
BEGIN
    FOR c IN SELECT repo, id FROM commits ORDER BY repo, seq LOOP
        UPDATE commits k SET policy_revision = COALESCE(
            (SELECT p.revision FROM commit_pointers p
             WHERE p.repo = c.repo AND p.commit_id = c.id AND p.path = '.pyn/pyn.toml'),
            CASE WHEN k.parent IS NULL THEN 0
                 ELSE (SELECT f.policy_revision FROM commits f WHERE f.repo = c.repo AND f.id = k.parent) END)
        WHERE k.repo = c.repo AND k.id = c.id;
    END LOOP;
END
$backfill$;
