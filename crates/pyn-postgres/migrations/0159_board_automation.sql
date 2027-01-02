-- lock-ok: new nullable or defaulted columns on board tables only
-- Statuses that close issues, and the organization's board automations (pyn#3062).
ALTER TABLE board_statuses ADD COLUMN closes_as text;
-- The status an item had before a closing one. No key: the release before removes statuses without looking here.
ALTER TABLE board_items ADD COLUMN earlier_status_id bigint;
ALTER TABLE board_numbers
    ADD COLUMN move_changes_state boolean NOT NULL DEFAULT true,
    ADD COLUMN reopen_restores_status boolean NOT NULL DEFAULT true;
