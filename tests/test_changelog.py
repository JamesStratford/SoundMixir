import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("changelog", Path(__file__).parents[1] / "scripts/changelog.py")
changelog = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(changelog)


class ParseTests(unittest.TestCase):
    def test_tag_is_the_version_and_lines_are_notes(self):
        parsed = changelog.parse("v1.06", "- Added AI control\n\n- Fixed ESP drift\n")
        self.assertEqual(parsed, {"version": "v1.06", "notes": "- Added AI control\n- Fixed ESP drift"})

    def test_windows_line_endings_and_signatures_are_not_notes(self):
        message = "- Faster loader\r\n-----BEGIN PGP SIGNATURE-----\r\nabc\r\n-----END PGP SIGNATURE-----\r\n"
        self.assertEqual(changelog.parse("v1.06.1", message)["notes"], "- Faster loader")
        ssh = "- Faster loader\n-----BEGIN SSH SIGNATURE-----\nabc\n-----END SSH SIGNATURE-----\n"
        self.assertEqual(changelog.parse("v1.06.1", ssh)["notes"], "- Faster loader")

    def test_rejects_bad_versions_and_empty_or_oversized_notes(self):
        cases = [("1.06", "- a"), ("v1", "- a"), ("v1.06-rc", "- a"), ("v1.06", ""), ("v1.06", None),
                 ("v1.06", "\n\n"), ("v1.06", "- line\n" * 21), ("v1.06", "- " + "x" * 1501),
                 ("v1.06", "- bell\a")]
        for tag, message in cases:
            with self.subTest(tag=tag, message=str(message)[:20]), self.assertRaises(changelog.ChangelogError):
                changelog.parse(tag, message)


class PushedTagTests(unittest.TestCase):
    def request(self, object_type):
        responses = {
            "repos/owner/repo/git/ref/tags/v1.06": {"object": {"type": object_type, "sha": "f" * 40}},
            f"repos/owner/repo/git/tags/{'f' * 40}": {"message": "- Fixed ESP drift\n"},
        }
        return responses.__getitem__

    def test_reads_an_annotated_tag_message(self):
        self.assertEqual(changelog.pushed_tag_message("owner/repo", "v1.06", self.request("tag")),
                         "- Fixed ESP drift\n")

    def test_lightweight_tags_have_no_notes(self):
        with self.assertRaisesRegex(changelog.ChangelogError, "lightweight"):
            changelog.pushed_tag_message("owner/repo", "v1.06", self.request("commit"))


class LocalTagTests(unittest.TestCase):
    def test_check_reads_annotated_tags_and_rejects_lightweight_ones(self):
        identity = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "tag.gpgSign=false",
                    "-c", "commit.gpgSign=false"]
        with tempfile.TemporaryDirectory() as directory:
            previous = os.getcwd()
            os.chdir(directory)
            try:
                for args in (["init", "-q"], [*identity, "commit", "-q", "--allow-empty", "-m", "base"],
                             [*identity, "tag", "-a", "v1.06", "-m", "- Added AI control", "-m", "- Fixed ESP drift"],
                             ["tag", "v1.07"]):
                    subprocess.run(["git", *args], check=True, capture_output=True)
                message = changelog.local_tag_message("v1.06")
                self.assertEqual(changelog.parse("v1.06", message)["notes"],
                                 "- Added AI control\n- Fixed ESP drift")
                with self.assertRaisesRegex(changelog.ChangelogError, "lightweight"):
                    changelog.local_tag_message("v1.07")
                with self.assertRaisesRegex(changelog.ChangelogError, "No local tag"):
                    changelog.local_tag_message("v9.9")
            finally:
                os.chdir(previous)


if __name__ == "__main__":
    unittest.main()
