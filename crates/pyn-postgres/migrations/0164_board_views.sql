-- Saved views of a board (pyn#3078). Nothing the release before reads changes; they go with their board.
CREATE TABLE board_views (
    id            bigserial   PRIMARY KEY,
    board_id      bigint      NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    position      bigint      NOT NULL,
    name          text        NOT NULL,
    layout        text        NOT NULL,
    filter        text        NOT NULL,
    sort          text,
    group_by      text,
    slice_by      text,
    hidden_fields text[]      NOT NULL,
    column_order  text[]      NOT NULL,
    version       bigint      NOT NULL,
    created_at    timestamptz NOT NULL,
    updated_at    timestamptz NOT NULL
);
CREATE INDEX board_views_board_idx ON board_views (board_id, position);
