-- A repository and a lock name their owner account, so a rename carries them with it and no name is left to claim.
ALTER TABLE repositories
    ADD CONSTRAINT repositories_owner_fk FOREIGN KEY (owner) REFERENCES users (id) ON UPDATE CASCADE NOT VALID;
ALTER TABLE repositories VALIDATE CONSTRAINT repositories_owner_fk;
ALTER TABLE locks
    ADD CONSTRAINT locks_owner_fk FOREIGN KEY (owner) REFERENCES users (id) ON UPDATE CASCADE NOT VALID;
ALTER TABLE locks VALIDATE CONSTRAINT locks_owner_fk;
