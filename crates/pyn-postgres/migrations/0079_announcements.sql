-- Short notes a server administrator publishes to every signed-in user, newest first by id. created_by is a name
-- without a foreign key, like server_invitations.created_by, so deleting an account keeps what it published.
CREATE TABLE announcements (
    id         bigserial   PRIMARY KEY,
    title      text        NOT NULL,
    link       text,
    created_by text        NOT NULL,
    created_at timestamptz NOT NULL
);
