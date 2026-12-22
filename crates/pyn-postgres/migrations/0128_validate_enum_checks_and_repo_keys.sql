-- Validation holds no lock that blocks writes. A constraint that existing rows violate stays NOT VALID, which still
-- checks every new row, and is reported so the rows can be repaired by hand (see docs/deployment).
DO $$
DECLARE c record;
BEGIN
    FOR c IN
        SELECT conrelid::regclass AS tbl, conname FROM pg_constraint
        WHERE NOT convalidated
          AND conname IN ('memberships_role_check', 'users_kind_check', 'users_signup_check', 'repositories_visibility_check',
                          'repositories_object_format_check', 'tokens_repo_access_check',
                          'locks_repo_fk', 'revisions_repo_fk', 'path_keys_repo_fk', 'repo_commits_repo_fk', 'commits_repo_fk',
                          'commit_pointers_repo_fk', 'branches_repo_fk', 'trees_repo_fk', 'repo_objects_repo_fk',
                          'lfs_objects_repo_fk', 'pull_requests_repo_fk')
          AND connamespace = current_schema()::regnamespace
    LOOP
        BEGIN
            EXECUTE format('ALTER TABLE %s VALIDATE CONSTRAINT %I', c.tbl, c.conname);
        EXCEPTION WHEN check_violation OR foreign_key_violation THEN
            RAISE NOTICE '% on % left NOT VALID: existing rows violate it', c.conname, c.tbl;
        END;
    END LOOP;
END $$;
