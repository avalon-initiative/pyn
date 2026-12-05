-- The hash of a repository's object ids. The default covers existing rows and inserts by earlier releases.
ALTER TABLE repositories ADD COLUMN object_format text NOT NULL DEFAULT 'sha256';
