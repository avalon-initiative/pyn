-- An organization's own webhooks (decision #2050). Keyed by the account id, so they go with the organization and
-- never pass to a later one of the same name.
ALTER TABLE webhook_subscriptions
    ADD COLUMN org_id text REFERENCES users (account_id) ON DELETE CASCADE,
    ADD CONSTRAINT webhook_subscriptions_one_scope CHECK (repo_id IS NULL OR org_id IS NULL);

CREATE INDEX webhook_subscriptions_org_idx ON webhook_subscriptions (org_id) WHERE org_id IS NOT NULL;

ALTER TABLE webhook_events ADD COLUMN owner_id text;

-- A server of the previous release reads an organization's subscription as a server one; this keeps every event that
-- is not that organization's from being queued for it.
CREATE FUNCTION webhook_keep_to_organization() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1
                 FROM webhook_subscriptions s
                 JOIN webhook_events e ON e.id = NEW.event_id
                WHERE s.id = NEW.subscription_id AND s.org_id IS NOT NULL AND e.owner_id IS DISTINCT FROM s.org_id) THEN
        RETURN NULL;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER webhook_deliveries_keep_to_organization
    BEFORE INSERT ON webhook_deliveries
    FOR EACH ROW EXECUTE FUNCTION webhook_keep_to_organization();
