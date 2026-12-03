import json
from pathlib import Path
import subprocess
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parents[1] / "scripts"))
import rollback


class FakeReleases:
    def __init__(self, **releases):
        self.releases = releases
        self.edits = []

    def __call__(self, *args):
        if args[:3] == ("gh", "release", "view"):
            tag = args[3]
            if tag not in self.releases:
                return subprocess.CompletedProcess(args, 1, "", "release not found")
            release = dict(dict(tagName=tag, isDraft=False, isPrerelease=False, body="- notes"),
                           **self.releases[tag])
            return subprocess.CompletedProcess(args, 0, json.dumps(release), "")
        self.edits.append(args[3:])
        return subprocess.CompletedProcess(args, 0, "", "")


class RollbackTests(unittest.TestCase):
    def test_pins_the_earlier_release_as_latest(self):
        gh = FakeReleases(**{"v1.06": {}})
        self.assertEqual(rollback.rollback("v1.06", run=gh), ["pinned v1.06 as Latest"])
        self.assertEqual(gh.edits, [("v1.06", "--latest")])

    def test_withdraws_the_bad_release_before_pinning(self):
        gh = FakeReleases(**{"v1.06": {}, "v1.07": {"body": "- Broke the mic"}})
        rollback.rollback("v1.06", "v1.07", gh)
        withdraw, pin = gh.edits
        self.assertEqual(withdraw[:3], ("v1.07", "--prerelease", "--latest=false"))
        notes = withdraw[withdraw.index("--notes") + 1]
        self.assertTrue(notes.startswith(rollback.WITHDRAWN_MARK))
        self.assertIn("v1.06", notes)
        self.assertTrue(notes.endswith("- Broke the mic"))
        self.assertEqual(pin, ("v1.06", "--latest"))

    def test_withdrawing_twice_does_not_stack_warnings(self):
        body = rollback.withdrawn_body("- notes", "v1.07", "v1.06")
        self.assertEqual(rollback.withdrawn_body(body, "v1.07", "v1.06"), body)

    def test_restores_only_a_published_release(self):
        for state in ({"isPrerelease": True}, {"isDraft": True}):
            with self.subTest(state=state), self.assertRaisesRegex(ValueError, "not a published release"):
                rollback.rollback("v1.06", run=FakeReleases(**{"v1.06": state}))
        with self.assertRaisesRegex(ValueError, "Looking up release v1.05"):
            rollback.rollback("v1.05", run=FakeReleases())

    def test_refuses_non_versions_and_the_same_release_twice(self):
        for restore, bad in (("uat", None), ("v1.06", "uat"), ("1.06", None), ("v1.06", "v1.06")):
            with self.subTest(restore=restore, bad=bad), self.assertRaises(ValueError):
                rollback.rollback(restore, bad, FakeReleases(**{"v1.06": {}}))


if __name__ == "__main__":
    unittest.main()
