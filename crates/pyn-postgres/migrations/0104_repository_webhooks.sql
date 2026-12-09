-- Repository events belong to the repository (decision #2050): a subscription with a repo_id receives that
-- repository's events and goes with it; one without receives the server's own. A repository webhook is not tied to
-- its creator, so the account rules on created_by apply to server subscriptions only.
ALTER TABLE webhook_subscriptions
    ADD COLUMN repo_id text REFERENCES repositories (id) ON DELETE CASCADE;

CREATE INDEX webhook_subscriptions_repo_idx ON webhook_subscriptions (repo_id) WHERE repo_id IS NOT NULL;

-- Clean break: server subscriptions stop receiving repository events. A filter that listed only such types
-- would now mean every type, so it is turned off instead, and what was queued for them is dropped.
DELETE FROM webhook_deliveries d
 USING webhook_events e
 WHERE d.event_id = e.id
   AND d.status = 'pending'
   AND e.event_type LIKE 'lock.%';

UPDATE webhook_subscriptions s
   SET event_types = k.kept,
       enabled = s.enabled AND NOT (cardinality(s.event_types) > 0 AND cardinality(k.kept) = 0),
       updated_at = now()
  FROM (SELECT id,
               ARRAY(SELECT t FROM unnest(event_types) AS t
                      WHERE t NOT LIKE 'lock.%') AS kept
          FROM webhook_subscriptions) k
 WHERE k.id = s.id AND k.kept <> s.event_types;
