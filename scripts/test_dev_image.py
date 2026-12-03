#!/usr/bin/env python3
"""Self-test for dev_image.py: tag names and which package versions may be removed."""
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from dev_image import BRANCH_LABEL, branch_key, contributor_of, plan_prune, plan_remove, tag_for  # noqa: E402


def version(ident: int, *tags: str) -> dict:
    return {"id": ident, "created_at": f"2026-01-{ident:02d}T00:00:00Z", "metadata": {"container": {"tags": list(tags)}}}


def ids(versions: list[dict]) -> list[int]:
    return sorted(v["id"] for v in versions)


PROTECTED = [
    version(1),
    version(2, "v1.2.3", "latest"),
    version(3, "main"),
    version(4, "sha256-" + "a" * 64),
    version(5, "ann-dev-0000005", "v1.2.4"),
    version(6, "ann-dev-0000006", "latest"),
    version(7, "ann-dev-000007"),
    version(8, "Ann-dev-0000008"),
    version(9, "ann-dev-0000009-extra"),
]


class Names(unittest.TestCase):
    def test_contributor(self):
        self.assertEqual(contributor_of("LunarVagabond"), "lunarvagabond")
        self.assertEqual(contributor_of("dependabot[bot]"), "dependabot-bot")
        self.assertEqual(contributor_of("a_b;$(x)"), "a-b-x")
        self.assertRaises(ValueError, contributor_of, "[]")

    def test_tag(self):
        self.assertEqual(tag_for("Ann", "a1b2c3d" + "0" * 33), "ann-dev-a1b2c3d")
        self.assertRaises(ValueError, tag_for, "ann", "main")


class Prune(unittest.TestCase):
    def test_keeps_two_newest(self):
        versions = [version(i, f"ann-dev-000000{i - 10}") for i in (11, 12, 13, 14)]
        self.assertEqual(ids(plan_prune(versions, "ann", "ann-dev-0000004")), [11, 12])

    def test_keeps_current_even_when_oldest(self):
        versions = [version(i, f"ann-dev-000000{i - 10}") for i in (11, 12, 13)]
        self.assertEqual(ids(plan_prune(versions, "ann", "ann-dev-0000001")), [12])

    def test_never_touches_others(self):
        others = [
            version(20, "bob-dev-0000001"),
            version(21, "ann-bee-dev-0000001"),
            version(22, "ann-dev-0000001", "bob-dev-0000001"),
        ]
        mine = [version(i, f"ann-dev-00000{i}") for i in (23, 24, 25)]
        self.assertEqual(ids(plan_prune(PROTECTED + others + mine, "ann", "ann-dev-0000025")), [23])


class Remove(unittest.TestCase):
    def test_only_the_branch(self):
        here, there = branch_key("12-here"), branch_key("13-there")
        labels = {30: here, 31: there, 32: here}
        versions = PROTECTED + [version(30, "ann-dev-0000030"), version(31, "ann-dev-0000031"),
                                version(32, "bob-dev-0000032"), version(33, "ann-dev-0000033")]
        found = plan_remove(versions, here, lambda v: {BRANCH_LABEL: labels.get(v["id"], here if v["id"] < 30 else "")})
        self.assertEqual(ids(found), [30, 32])


if __name__ == "__main__":
    unittest.main()
