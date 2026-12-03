-- Ids of deleted repositories: an upload still in flight must not record content for one.
CREATE TABLE deleted_repositories (
    id text PRIMARY KEY
);
