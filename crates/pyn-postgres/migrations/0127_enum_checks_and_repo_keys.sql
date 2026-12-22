-- An older server may still write while this runs. Waiting for these tables one at a time deadlocks with a repository
-- delete, which takes them in another order, so all are taken at once or none, trying again for up to a minute.
DO $$
BEGIN
    FOR attempt IN 1..600 LOOP
        BEGIN
            LOCK TABLE memberships, users, repositories, tokens, locks, revisions, path_keys, repo_commits, commits,
                       commit_pointers, branches, trees, repo_objects, lfs_objects, pull_requests
                IN ACCESS EXCLUSIVE MODE NOWAIT;
            EXIT;
        EXCEPTION WHEN lock_not_available THEN
            IF attempt = 600 THEN
                RAISE;
            END IF;
            PERFORM pg_sleep(0.1);
        END;
    END LOOP;
END $$;

-- Constraints added NOT VALID check every new write at once and scan nothing under lock; 0128 validates them.
-- The release before this one writes only the values below, and deletes a repository's rows before the repository.
ALTER TABLE memberships
    ADD CONSTRAINT memberships_role_check CHECK (role IN ('reader', 'writer', 'maintainer', 'admin')) NOT VALID;
ALTER TABLE users
    ADD CONSTRAINT users_kind_check CHECK (kind IN ('user', 'org')) NOT VALID,
    ADD CONSTRAINT users_signup_check CHECK (signup IN ('pending_verification', 'pending_approval', 'active')) NOT VALID;
ALTER TABLE repositories
    ADD CONSTRAINT repositories_visibility_check CHECK (visibility IN ('public', 'private')) NOT VALID,
    ADD CONSTRAINT repositories_object_format_check CHECK (object_format IN ('sha1', 'sha256')) NOT VALID;
ALTER TABLE tokens
    ADD CONSTRAINT tokens_repo_access_check CHECK (repo_access IN ('public', 'all', 'selected')) NOT VALID;

ALTER TABLE locks            ADD CONSTRAINT locks_repo_fk            FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE revisions        ADD CONSTRAINT revisions_repo_fk        FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE path_keys        ADD CONSTRAINT path_keys_repo_fk        FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE repo_commits     ADD CONSTRAINT repo_commits_repo_fk     FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE commits          ADD CONSTRAINT commits_repo_fk          FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE commit_pointers  ADD CONSTRAINT commit_pointers_repo_fk  FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE branches         ADD CONSTRAINT branches_repo_fk         FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE trees            ADD CONSTRAINT trees_repo_fk            FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE repo_objects     ADD CONSTRAINT repo_objects_repo_fk     FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE lfs_objects      ADD CONSTRAINT lfs_objects_repo_fk      FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
ALTER TABLE pull_requests    ADD CONSTRAINT pull_requests_repo_fk    FOREIGN KEY (repo) REFERENCES repositories (id) ON DELETE CASCADE NOT VALID;
