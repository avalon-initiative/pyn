-- lock-ok: nullable columns and a backfill on board history, which no release has
-- What a completed sprint recorded of each issue (pyn#3089), beside the kind, which says open or closed.
ALTER TABLE board_item_events
    ADD COLUMN state_reason text,
    ADD COLUMN closed_at timestamptz;

-- Sprints completed before this take what their issues have now.
UPDATE board_item_events e SET status_id = s.id, status_name = s.name
    FROM board_items i JOIN board_statuses s ON s.id = i.status_id
    WHERE e.kind IN ('sprint_finished', 'sprint_carried') AND i.board_id = e.board_id AND i.repo = e.repo
        AND i.kind = e.item_kind AND i.number = e.item_number;
UPDATE board_item_events e SET state_reason = i.state_reason, closed_at = i.closed_at
    FROM issues i
    WHERE e.kind = 'sprint_finished' AND e.item_kind = 'issue' AND i.repo = e.repo AND i.number = e.item_number
        AND i.state = 'closed';
