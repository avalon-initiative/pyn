-- An optional Markdown body and an optional expiry; existing announcements keep no expiry.
ALTER TABLE announcements ADD COLUMN body text, ADD COLUMN expires_at timestamptz;
