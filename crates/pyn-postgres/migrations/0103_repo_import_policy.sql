-- The policy of an imported repository until its default branch has a policy file (decision #2092); null for the rest.
ALTER TABLE repositories ADD COLUMN import_policy text;
