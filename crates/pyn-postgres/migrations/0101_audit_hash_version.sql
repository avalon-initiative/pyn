-- The encoding of each audit hash (docs/concepts/integrity.md), filled from the fields; no hash changes.
-- No default: earlier releases insert without it, and a null is read from the fields.
ALTER TABLE audit_events ADD COLUMN hash_version integer;
UPDATE audit_events SET hash_version = CASE
    WHEN cardinality(time_names) > 0 THEN 3
    WHEN acting_admin IS NOT NULL THEN 2
    ELSE 1
END;
