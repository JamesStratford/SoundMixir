import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).parents[1] / "scripts"))
import candidate
import deliver


class FakeGh:
    """Records gh calls; `existing` names releases that `gh release view` finds."""

    def __init__(self, *existing, failing=()):
        self.existing = set(existing)
        self.failing = set(failing)
        self.calls = []

    def __call__(self, *args):
        self.calls.append(args)
        if args[:3] == ("gh", "release", "view"):
            found = args[3] in self.existing
            return subprocess.CompletedProcess(args, 0 if found else 1, "{}", "" if found else "release not found")
        failed = args[2] in self.failing
        return subprocess.CompletedProcess(args, 1 if failed else 0, "", "boom" if failed else "")

    def commands(self):
        return [call[2] for call in self.calls]


class DeliverTests(unittest.TestCase):
    repo = "owner/repo"
    sha = "a" * 40
    tree = "b" * 40

    def write_candidate(self, directory, ref="refs/heads/test", run_id="123"):
        binaries = directory / "release"
        binaries.mkdir()
        for name in candidate.BINARIES:
            (binaries / name).write_bytes(name.encode())
        promotion = candidate.package_build(directory, self.sha, "refs/heads/test", "123", self.tree, binaries)
        if ref.startswith("refs/tags/"):
            promotion = dict(promotion, stage="release", ref=ref, run_id=run_id, build_run_id="123")
            (directory / "changelog.json").write_text(json.dumps({"version": ref[10:], "notes": "- Fixed it"}))
        (directory / "promotion.json").write_text(json.dumps(promotion))
        return promotion

    def test_stage_follows_the_ref(self):
        self.assertEqual(deliver.stage_of("refs/heads/test"), "uat")
        self.assertEqual(deliver.stage_of("refs/heads/hotfix/v1.06.1"), "uat")
        self.assertEqual(deliver.stage_of("refs/tags/v1.06"), "release")
        for ref in ("refs/heads/dev", "refs/heads/release", "refs/tags/uat"):
            with self.subTest(ref=ref), self.assertRaises(ValueError):
                deliver.stage_of(ref)

    def test_prepare_refuses_a_receipt_from_another_run(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            self.write_candidate(directory)
            stage, _ = deliver.prepare(directory, self.sha, "refs/heads/test", "123", self.tree)
            self.assertEqual(stage, "uat")
            for commit, ref, run_id in (("c" * 40, "refs/heads/test", "123"),
                                        (self.sha, "refs/heads/hotfix/v1.06.1", "123"),
                                        (self.sha, "refs/heads/test", "456")):
                with self.subTest(ref=ref, run_id=run_id), self.assertRaisesRegex(ValueError, "does not match"):
                    deliver.prepare(directory, commit, ref, run_id, self.tree)

    def test_prepare_refuses_altered_bytes(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            self.write_candidate(directory)
            (directory / candidate.PACKAGE).write_bytes(b"altered")
            with self.assertRaises(ValueError):
                deliver.prepare(directory, self.sha, "refs/heads/test", "123", self.tree)

    def test_uat_replaces_the_previous_tester_build(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            promotion = self.write_candidate(directory)
            gh = FakeGh("uat")
            deliver.publish_uat(directory, promotion, self.repo, gh)
            self.assertEqual(gh.commands(), ["view", "delete", "create"])
            create = gh.calls[-1]
            self.assertIn("--prerelease", create)
            self.assertIn("--latest=false", create)
            self.assertEqual(create[create.index("--target") + 1], self.sha)

    def test_first_uat_build_has_nothing_to_replace(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            promotion = self.write_candidate(directory)
            gh = FakeGh()
            deliver.publish_uat(directory, promotion, self.repo, gh)
            self.assertEqual(gh.commands(), ["view", "create"])

    def test_release_publishes_the_tag_with_its_notes_as_latest(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            promotion = self.write_candidate(directory, "refs/tags/v1.06", "999")
            gh = FakeGh()
            self.assertEqual(deliver.publish_release(directory, promotion, self.repo, gh), "v1.06")
            create = gh.calls[-1]
            self.assertEqual(create[3], "v1.06")
            self.assertIn("--verify-tag", create)
            self.assertIn("--latest", create)
            notes = (directory / "release-notes.md").read_text()
            self.assertTrue(notes.startswith("- Fixed it"))
            self.assertIn(promotion["package_sha256"], notes)

    def test_a_published_version_is_never_replaced(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            promotion = self.write_candidate(directory, "refs/tags/v1.06", "999")
            gh = FakeGh("v1.06")
            with self.assertRaisesRegex(ValueError, "already exists"):
                deliver.publish_release(directory, promotion, self.repo, gh)
            self.assertEqual(gh.commands(), ["view"])

    def test_gh_failures_fail_the_delivery(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            promotion = self.write_candidate(directory)
            with self.assertRaisesRegex(ValueError, "Publishing the UAT build failed"):
                deliver.publish_uat(directory, promotion, self.repo, FakeGh(failing=("create",)))


if __name__ == "__main__":
    unittest.main()
