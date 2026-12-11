-- pyn_object::fold_key of each path, filled at start for existing rows: a write to any spelling of a live file needs its lock.
ALTER TABLE path_keys ADD COLUMN fold_key text;
CREATE INDEX path_keys_fold ON path_keys (repo, fold_key);
