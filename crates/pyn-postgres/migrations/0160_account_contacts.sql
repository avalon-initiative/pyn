-- Contact details a person chose to add; no row until then. They follow a rename and go with the account.
CREATE TABLE account_contacts (
    user_id    text        PRIMARY KEY REFERENCES users (id) ON UPDATE CASCADE ON DELETE CASCADE,
    email      text,
    phone      text,
    chat       text,
    updated_at timestamptz NOT NULL
);
