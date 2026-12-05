-- Mixed into the key of device proofs, so ending every session also ends the proofs.
CREATE TABLE device_generation (
    singleton  boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    generation text    NOT NULL
);
