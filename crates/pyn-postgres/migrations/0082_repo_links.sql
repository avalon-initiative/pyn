-- A repository's named links, parallel arrays in the order given (docs/concepts/repositories.md); a website becomes "Website".
ALTER TABLE repositories ADD COLUMN link_names text[] NOT NULL DEFAULT '{}', ADD COLUMN link_urls text[] NOT NULL DEFAULT '{}';
UPDATE repositories SET link_names = ARRAY['Website'], link_urls = ARRAY[website] WHERE website IS NOT NULL;
ALTER TABLE repositories DROP COLUMN website;
