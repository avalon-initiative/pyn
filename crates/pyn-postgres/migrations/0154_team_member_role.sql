-- A member's management role in the team. The default keeps the previous release's inserts working.
ALTER TABLE team_members ADD COLUMN IF NOT EXISTS role text NOT NULL DEFAULT 'member';
