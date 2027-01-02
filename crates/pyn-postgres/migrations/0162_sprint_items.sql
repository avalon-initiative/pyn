-- lock-ok: nullable columns and indexes on board tables only
-- Issues in sprints (pyn#3071). The release before neither reads nor writes the columns.
-- Only a planned or running sprint is set here, so the index keeps an issue in one of them at most.
ALTER TABLE board_items ADD COLUMN sprint_id bigint;
-- Cleared by the delete, so the release before can still delete a sprint.
ALTER TABLE board_items ADD CONSTRAINT board_items_sprint_fk FOREIGN KEY (board_id, sprint_id)
    REFERENCES sprints (board_id, id) ON DELETE SET NULL (sprint_id);
CREATE INDEX board_items_sprint_idx ON board_items (board_id, sprint_id);
CREATE UNIQUE INDEX board_items_open_sprint_idx ON board_items (repo, kind, number) WHERE sprint_id IS NOT NULL;

-- No keys to sprints: these rows are what a completed sprint held.
ALTER TABLE board_item_events
    ADD COLUMN sprint_id bigint,
    ADD COLUMN sprint_number bigint,
    ADD COLUMN sprint_title text,
    ADD COLUMN from_sprint_id bigint,
    ADD COLUMN from_sprint_number bigint,
    ADD COLUMN from_sprint_title text;
CREATE INDEX board_item_events_from_sprint_idx ON board_item_events (board_id, from_sprint_id)
    WHERE from_sprint_id IS NOT NULL;
