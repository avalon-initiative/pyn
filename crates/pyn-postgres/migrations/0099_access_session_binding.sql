-- The web session an access session is bound to. Sessions started before have none and are recorded as ended.
ALTER TABLE access_sessions ADD COLUMN admin_session text NOT NULL DEFAULT '';
