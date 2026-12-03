import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).parents[1] / "scripts"))
import candidate


class CandidateTests(unittest.TestCase):
    repo = "owner/repo"
    sha = "a" * 40
    tree = "b" * 40

    def build_run(self, **changes):
        run = dict(id=123, status="completed", conclusion="success", event="push",
                   head_sha=self.sha, head_branch="test", head_repository={"full_name": self.repo},
                   path=".github/workflows/ci.yml")
        run.update(changes)
        return run

    def runs(self, *runs):
        return lambda _: {"workflow_runs": list(runs)}

    def write_binaries(self, directory, names=candidate.BINARIES):
        binaries = directory / "release"
        binaries.mkdir()
        for name in names:
            (binaries / name).write_bytes(f"verified {name} bytes".encode())
        return binaries

    def write_candidate(self, directory, build_changes=None):
        binaries = self.write_binaries(directory)
        promotion = candidate.package_build(directory, self.sha, "refs/heads/test", "123", self.tree, binaries)
        if build_changes:
            build = json.loads((directory / "build.json").read_text())
            (directory / "build.json").write_text(json.dumps(dict(build, **build_changes)))
        return (directory / candidate.PACKAGE).read_bytes(), promotion

    def test_only_test_and_hotfix_branches_build(self):
        for ref in ("refs/heads/test", "refs/heads/hotfix/v1.06.1"):
            with self.subTest(ref=ref):
                self.assertTrue(candidate.is_build_ref(ref))
        for ref in ("refs/heads/dev", "refs/heads/release", "refs/heads/hotfix/", "refs/heads/feature",
                    "refs/tags/v1.06", "test", ""):
            with self.subTest(ref=ref):
                self.assertFalse(candidate.is_build_ref(ref))

    def test_only_version_tags_release(self):
        for ref in ("refs/tags/v1.06", "refs/tags/v1.06.1", "refs/tags/v2.0.0.1"):
            with self.subTest(ref=ref):
                self.assertTrue(candidate.is_release_ref(ref))
        for ref in ("refs/tags/1.06", "refs/tags/v1", "refs/tags/v1.06-rc", "refs/heads/v1.06",
                    "refs/tags/archive/2026-09-08/x", ""):
            with self.subTest(ref=ref):
                self.assertFalse(candidate.is_release_ref(ref))

    def test_test_branch_builds_only_dev_commits(self):
        def compare(status):
            def request(path):
                self.assertEqual(path, f"repos/{self.repo}/compare/dev...{self.sha}")
                return {"status": status}
            return request
        for status in ("behind", "identical"):
            with self.subTest(status=status):
                candidate.require_on_trunk(self.repo, self.sha, "refs/heads/test", compare(status))
        for status in ("ahead", "diverged"):
            with self.subTest(status=status), self.assertRaisesRegex(ValueError, "not on dev"):
                candidate.require_on_trunk(self.repo, self.sha, "refs/heads/test", compare(status))
        candidate.require_on_trunk(self.repo, self.sha, "refs/heads/hotfix/esp",
                                   lambda _: self.fail("hotfixes branch from tags, not dev"))

    def test_selects_first_successful_build_so_a_rerun_never_swaps_bytes(self):
        selected = candidate.select_build_run(self.repo, self.sha, self.runs(
            self.build_run(id=456), self.build_run(id=123)))
        self.assertEqual(selected["id"], 123)

    def test_hotfix_and_manual_builds_count(self):
        for change in (dict(head_branch="hotfix/esp"), dict(event="workflow_dispatch")):
            with self.subTest(change=change):
                run = self.build_run(**change)
                self.assertEqual(candidate.select_build_run(self.repo, self.sha, self.runs(run)), run)

    def test_ignores_tag_pr_fork_and_other_workflow_runs(self):
        for change in (dict(head_branch="v1.06"), dict(event="pull_request"),
                       dict(head_branch="feature"), dict(head_branch="dev"), dict(head_sha="d" * 40),
                       dict(head_repository={"full_name": "fork/repo"}),
                       dict(path=".github/workflows/other.yml")):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "never built"):
                candidate.select_build_run(self.repo, self.sha, self.runs(self.build_run(**change)))

    def test_unfinished_or_failed_builds_cannot_release(self):
        with self.assertRaisesRegex(ValueError, "not finished"):
            candidate.select_build_run(self.repo, self.sha, self.runs(self.build_run(status="in_progress")))
        with self.assertRaisesRegex(ValueError, "No build of this commit passed"):
            candidate.select_build_run(self.repo, self.sha, self.runs(self.build_run(conclusion="failure")))

    def test_release_requires_a_successful_uat_delivery(self):
        def jobs(*listed):
            return lambda _: {"jobs": list(listed)}
        delivered = dict(name="Deliver to UAT", conclusion="success", completed_at="2026-11-15T01:00:00Z")
        self.assertEqual(candidate.uat_delivery(self.repo, 123, jobs(delivered)), delivered)
        for listed in ([], [dict(delivered, conclusion="skipped")], [dict(delivered, name="Release x64")]):
            with self.subTest(listed=listed), self.assertRaisesRegex(ValueError, "did not deliver to UAT"):
                candidate.uat_delivery(self.repo, 123, jobs(*listed))

    def test_build_records_provenance_for_its_uat_delivery(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            payload, promotion = self.write_candidate(directory)
            digest = hashlib.sha256(payload).hexdigest()
            self.assertEqual(promotion["stage"], "uat")
            self.assertEqual(promotion["package_sha256"], digest)
            build = json.loads((directory / "build.json").read_text())
            self.assertEqual((build["commit"], build["ref"], build["run_id"]), (self.sha, "refs/heads/test", "123"))
            with zipfile.ZipFile(directory / candidate.PACKAGE) as archive:
                self.assertEqual(sorted(archive.namelist()), sorted(candidate.PACKAGE_CONTENTS))
            with self.assertRaises(ValueError):
                candidate.package_build(directory, self.sha, "refs/heads/feature", "123", self.tree)

    def test_build_refuses_a_package_missing_a_binary(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            binaries = self.write_binaries(directory, candidate.BINARIES[:-1])
            with self.assertRaisesRegex(ValueError, candidate.BINARIES[-1]):
                candidate.package_build(directory, self.sha, "refs/heads/test", "123", self.tree, binaries)

    def test_build_refuses_to_ship_without_the_legal_documents(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            binaries = self.write_binaries(directory)
            with patch.object(candidate, "LEGAL_DIRECTORY", directory),                     self.assertRaisesRegex(ValueError, "LICENSE.txt"):
                candidate.package_build(directory, self.sha, "refs/heads/test", "123", self.tree, binaries)

    def test_exact_bytes_and_full_tree_required(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            payload, _ = self.write_candidate(directory)
            self.assertEqual(candidate.verify(directory, self.tree), hashlib.sha256(payload).hexdigest())
            with self.assertRaises(ValueError):
                candidate.verify(directory, "changed source")
            (directory / candidate.PACKAGE).write_bytes(b"altered package")
            with self.assertRaises(ValueError):
                candidate.verify(directory, self.tree)

    def test_release_reuses_the_uat_bytes_of_the_tagged_commit(self):
        delivered = dict(name="Deliver to UAT", conclusion="success", completed_at="2026-11-15T01:00:00Z")

        def request(path):
            return {"jobs": [delivered]} if "/jobs" in path else {"workflow_runs": [self.build_run()]}

        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            payload, uat = self.write_candidate(directory)
            with patch.object(candidate, "command"):
                promotion = candidate.fetch_release(directory, self.repo, self.sha, "refs/tags/v1.06",
                                                    "999", self.tree, request)
            self.assertEqual(promotion["stage"], "release")
            self.assertEqual(promotion["package_sha256"], uat["package_sha256"])
            self.assertEqual((promotion["run_id"], promotion["build_run_id"]), ("999", "123"))
            self.assertEqual(promotion["uat_delivered_at"], delivered["completed_at"])
            self.assertEqual((directory / candidate.PACKAGE).read_bytes(), payload)

    def test_release_rejects_artifacts_from_another_build(self):
        delivered = dict(name="Deliver to UAT", conclusion="success", completed_at="2026-11-15T01:00:00Z")

        def request(path):
            return {"jobs": [delivered]} if "/jobs" in path else {"workflow_runs": [self.build_run()]}

        for change in (dict(commit="c" * 40), dict(run_id="456"), dict(ref="refs/heads/hotfix/x")):
            with self.subTest(change=change), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary)
                self.write_candidate(directory, change)
                with patch.object(candidate, "command"), self.assertRaises(ValueError):
                    candidate.fetch_release(directory, self.repo, self.sha, "refs/tags/v1.06",
                                            "999", self.tree, request)

    def test_release_needs_a_version_tag(self):
        with self.assertRaisesRegex(ValueError, "tags like v1.06"):
            candidate.fetch_release(Path("."), self.repo, self.sha, "refs/heads/test", "999", self.tree,
                                    lambda _: self.fail("must not query runs"))


if __name__ == "__main__":
    unittest.main()
