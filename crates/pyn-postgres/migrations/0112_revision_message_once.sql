-- A revision refers to its commit for the message, author and time instead of copying them (decision #2413). New
-- revisions (hash version 4 and later) leave those columns NULL and read them from the commit; one that predates this keeps its copy only when the commit's text would not give the same string back, so every
-- version 1 to 3 hash still verifies against exactly the message it covered.
ALTER TABLE revisions ALTER COLUMN message DROP NOT NULL, ALTER COLUMN created_at DROP NOT NULL;

CREATE FUNCTION revision_author_name(text, text, integer, text) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN $3 >= 4 THEN (SELECT c.author_name FROM commits c WHERE c.repo = $1 AND c.id = $2) ELSE $4 END
$$;

CREATE FUNCTION revision_author_email(text, text, integer, text) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN $3 >= 4 THEN (SELECT c.author_email FROM commits c WHERE c.repo = $1 AND c.id = $2) ELSE $4 END
$$;

CREATE FUNCTION revision_author_offset(text, text, integer, integer) RETURNS integer
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN $3 >= 4 THEN (SELECT c.author_offset FROM commits c WHERE c.repo = $1 AND c.id = $2) ELSE $4 END
$$;

CREATE FUNCTION revision_time(text, text, integer, timestamptz) RETURNS timestamptz
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN $3 >= 4 THEN (SELECT c.created_at FROM commits c WHERE c.repo = $1 AND c.id = $2) ELSE $4 END
$$;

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
