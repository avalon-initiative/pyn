-- Purging webhook events cascades into both tables by event_id.
CREATE INDEX IF NOT EXISTS webhook_deliveries_event_idx ON webhook_deliveries (event_id);
CREATE INDEX IF NOT EXISTS watch_notifications_event_idx ON watch_notifications (event_id);
CREATE INDEX IF NOT EXISTS memberships_user_idx ON memberships (user_id);
CREATE INDEX IF NOT EXISTS lfs_objects_object_idx ON lfs_objects (repo, object);
-- An account rename updates each of these name columns by the old name.
CREATE INDEX IF NOT EXISTS pull_requests_author_idx ON pull_requests (author);
CREATE INDEX IF NOT EXISTS pull_requests_merged_by_idx ON pull_requests (merged_by) WHERE merged_by IS NOT NULL;
CREATE INDEX IF NOT EXISTS pull_events_actor_idx ON pull_events (actor);
CREATE INDEX IF NOT EXISTS pull_events_subject_idx ON pull_events (subject) WHERE subject IS NOT NULL;
CREATE INDEX IF NOT EXISTS pull_reviews_reviewer_idx ON pull_reviews (reviewer);
CREATE INDEX IF NOT EXISTS pull_reviews_dismissed_by_idx ON pull_reviews (dismissed_by) WHERE dismissed_by IS NOT NULL;
CREATE INDEX IF NOT EXISTS pull_threads_author_idx ON pull_threads (author);
CREATE INDEX IF NOT EXISTS pull_threads_resolved_by_idx ON pull_threads (resolved_by) WHERE resolved_by IS NOT NULL;
CREATE INDEX IF NOT EXISTS pull_thread_comments_author_idx ON pull_thread_comments (author);
CREATE INDEX IF NOT EXISTS pull_review_requests_reviewer_idx ON pull_review_requests (reviewer);
CREATE INDEX IF NOT EXISTS pull_review_requests_requested_by_idx ON pull_review_requests (requested_by);
