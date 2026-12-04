-- When an owner deleted something, so backup copies drop it only once no kept dump can name it.
ALTER TABLE deleted_repositories ADD COLUMN deleted_at timestamptz NOT NULL DEFAULT now();
CREATE TABLE deleted_accounts (
    id         text PRIMARY KEY,
    deleted_at timestamptz NOT NULL DEFAULT now()
);
CREATE FUNCTION record_deleted_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO deleted_accounts (id) VALUES (OLD.account_id) ON CONFLICT DO NOTHING;
    RETURN OLD;
END $$;
CREATE TRIGGER users_record_deleted AFTER DELETE ON users FOR EACH ROW EXECUTE FUNCTION record_deleted_account();
