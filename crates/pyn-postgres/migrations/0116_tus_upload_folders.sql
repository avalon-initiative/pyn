-- Each resumable upload keeps its parts in a folder of its own, named by `upload`; a session from before has none.
-- `tus_removals` lists the folders of ended sessions until they are removed, so a stopped server finishes the job.
ALTER TABLE tus_sessions ADD COLUMN upload text;
CREATE TABLE tus_removals (
    repo       text        NOT NULL,
    upload     text        NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (repo, upload)
);
