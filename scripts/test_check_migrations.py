#!/usr/bin/env python3
import unittest

from check_migrations import lint


class Lint(unittest.TestCase):
    def test_flags(self):
        for sql in [
            "UPDATE revisions SET message = NULL;",
            "DELETE FROM audit_events WHERE a = 1;",
            "ALTER TABLE locks ALTER COLUMN x TYPE bigint;",
            "ALTER TABLE commits ALTER COLUMN x SET NOT NULL;",
            "ALTER TABLE trees ADD CONSTRAINT c CHECK (a > 0);",
            "CREATE INDEX i ON path_keys (a);",
        ]:
            self.assertTrue(lint(sql), sql)

    def test_allows(self):
        for sql in [
            "ALTER TABLE revisions ALTER COLUMN m DROP NOT NULL;",
            "ALTER TABLE trees ADD CONSTRAINT c CHECK (a > 0) NOT VALID;",
            "CREATE INDEX CONCURRENTLY i ON path_keys (a);",
            "UPDATE small SET a = 1;",
            "-- lock-ok: table is empty\nUPDATE revisions SET a = 1;",
            "-- UPDATE revisions\nSELECT 1;",
        ]:
            self.assertFalse(lint(sql), sql)


if __name__ == "__main__":
    unittest.main()
