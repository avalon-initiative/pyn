-- Keys are computed by the server (pyn_object::fold_key and path_key), which fills existing rows at start.
ALTER TABLE locks ADD COLUMN fold_key text;
CREATE INDEX locks_fold_key ON locks (repo, fold_key);

-- Every path a repository has a revision of, by its same-path key.
CREATE TABLE path_keys (
    repo text NOT NULL,
    path text NOT NULL,
    key  text NOT NULL,
    PRIMARY KEY (repo, path)
);
CREATE INDEX path_keys_key ON path_keys (repo, key);
