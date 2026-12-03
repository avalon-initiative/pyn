-- Sessions open before this count as used now, so none is idle on upgrade.
ALTER TABLE sessions ADD COLUMN last_used_at timestamptz NOT NULL DEFAULT now();
CREATE INDEX sessions_user_idx ON sessions (user_id);
CREATE INDEX sessions_idle_idx ON sessions (last_used_at);
