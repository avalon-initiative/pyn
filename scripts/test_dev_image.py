#!/usr/bin/env python3
"""Self-test for dev_image.py: tag names and which package versions may be removed."""
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from dev_image import children_of, contributor_of, plan_prune as _plan, tag_for  # noqa: E402


def version(ident: int, *tags: str) -> dict:
    return {"id": ident, "created_at": f"2026-01-{ident:02d}T00:00:00Z", "metadata": {"container": {"tags": list(tags)}}}


def plan_prune(versions, contributor, current, running=None):
    return _plan(versions, contributor, current, running)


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
    def test_keeps_the_newest_two_when_pin_unknown(self):
        versions = [version(i, f"ann-dev-000000{i - 10}") for i in (11, 12, 13)]
        self.assertEqual(ids(plan_prune(versions, "ann", "ann-dev-0000003")), [11])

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


if __name__ == "__main__":
    unittest.main()


class Pinned(unittest.TestCase):
    def test_keeps_one_when_pin_known(self):
        versions = [version(i, f"ann-dev-000000{i - 10}") for i in (11, 12, 13)]
        self.assertEqual(ids(plan_prune(versions, "ann", "ann-dev-0000003", "bob-dev-0000001")), [11, 12])

    def test_never_removes_running(self):
        versions = [version(i, f"ann-dev-000000{i - 10}") for i in (11, 12, 13)]
        self.assertEqual(ids(plan_prune(versions, "ann", "ann-dev-0000003", "ann-dev-0000001")), [12])


class Children(unittest.TestCase):
    def test_untagged_children_only(self):
        versions = [dict(version(31), name="sha256:aa"), dict(version(32), name="sha256:bb"),
                    dict(version(33, "v1.0.0"), name="sha256:cc"), dict(version(34), name="sha256:dd")]
        index = {"manifests": [{"digest": "sha256:aa"}, {"digest": "sha256:cc"}, {"digest": "sha256:bb"}]}
        self.assertEqual(ids(children_of(index, versions)), [31, 32])
