-- Nullable with no default: earlier releases insert without them, and later ones ignore them.
ALTER TABLE audit_events ADD COLUMN request_id text, ADD COLUMN operation_id text;
