-- A revision refers to its commit's message instead of copying it (decision #2413). New revisions leave `message`
-- NULL; one that predates this keeps its copy only when the commit's text would not give the same string back, so every
-- version 1 to 3 hash still verifies against exactly the message it covered.
ALTER TABLE revisions ALTER COLUMN message DROP NOT NULL;

CREATE FUNCTION revision_message(text, text, integer, text) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN $3 >= 4 THEN NULL ELSE COALESCE($4, (
        SELECT CASE WHEN right(c.message, 1) = E'\n' THEN left(c.message, -1) ELSE c.message END
        FROM commits c WHERE c.repo = $1 AND c.id = $2)) END
$$;

UPDATE revisions r SET message = NULL
FROM commits c
WHERE c.repo = r.repo AND c.id = r.commit_id AND r.message IS NOT NULL
  AND r.message = CASE WHEN right(c.message, 1) = E'\n' THEN left(c.message, -1) ELSE c.message END;
