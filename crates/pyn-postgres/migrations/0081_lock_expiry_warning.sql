-- The expiry a lock's `lock.expiring` was raised for; a renewal moves expires_at past it, a new lock clears it.
ALTER TABLE locks ADD COLUMN expiry_warned_for timestamptz;
