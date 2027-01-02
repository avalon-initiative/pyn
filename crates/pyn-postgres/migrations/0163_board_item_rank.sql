-- lock-ok: board tables only, which no release has
-- One manual order per board (pyn#3076). A sequence default puts new items last.
CREATE SEQUENCE board_items_rank_seq;
ALTER TABLE board_items ADD COLUMN rank bigint;
-- Items keep the order they were listed in: newest issue first.
UPDATE board_items b SET rank = placed.place
FROM (SELECT b.board_id, b.repo, b.kind, b.number,
             row_number() OVER (ORDER BY i.created_at DESC, b.repo COLLATE "C", b.number DESC) AS place
      FROM board_items b LEFT JOIN issues i ON i.repo = b.repo AND i.number = b.number) placed
WHERE b.board_id = placed.board_id AND b.repo = placed.repo AND b.kind = placed.kind AND b.number = placed.number;
SELECT setval('board_items_rank_seq', COALESCE((SELECT max(rank) FROM board_items), 0) + 1, false);
ALTER TABLE board_items ALTER COLUMN rank SET DEFAULT nextval('board_items_rank_seq');
ALTER TABLE board_items ALTER COLUMN rank SET NOT NULL;
ALTER SEQUENCE board_items_rank_seq OWNED BY board_items.rank;
-- Seals the board's page cursors, which hold a rank.
ALTER TABLE boards ADD COLUMN cursor_key bytea NOT NULL
    DEFAULT sha256(convert_to(gen_random_uuid()::text, 'UTF8'));
