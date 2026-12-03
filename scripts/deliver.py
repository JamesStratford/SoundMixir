"""Publish a verified candidate as a GitHub Release.

Branch builds (test, hotfix/*) replace the single `uat` prerelease that testers download.
A v* tag publishes the UAT-tested bytes as that version's release and marks it Latest,
with the tag message as its notes.

Usage:
    deliver.py    Runs in the CI delivery job, after the candidate artifact is in dist/.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import zipfile

import candidate

UAT_RELEASE = "uat"


def command(*args):
    return subprocess.run(args, text=True, capture_output=True)


def stage_of(ref):
    if candidate.is_release_ref(ref):
        return "release"
    if candidate.is_build_ref(ref):
        return "uat"
    raise ValueError(f"Nothing is delivered from {ref}")


def prepare(directory, commit, ref, run_id, expected_tree):
    """Checks the receipt the build or release job wrote against this run before publishing."""
    stage = stage_of(ref)
    promotion = json.loads((directory / "promotion.json").read_text())
    expected = dict(stage=stage, commit=commit, ref=ref, run_id=str(run_id), tree=expected_tree)
    mismatched = [key for key, value in expected.items() if promotion.get(key) != value]
    if mismatched:
        raise ValueError(f"Candidate receipt does not match this run: {', '.join(mismatched)}")
    digest = candidate.verify(directory, expected_tree)
    if promotion.get("package_sha256") != digest:
        raise ValueError("Candidate receipt checksum does not match the package")
    return stage, promotion


def read_notes(directory):
    changelog = json.loads((directory / "changelog.json").read_text())
    if not changelog.get("notes"):
        raise ValueError("A release needs the notes from its tag")
    return changelog["notes"]


def uat_notes(promotion, repository):
    return (f"Tester build of `{promotion['commit']}` from `{promotion['ref']}`. "
            "Not a customer release; it is replaced by the next tester build.\n\n"
            f"SHA-256 `{promotion['package_sha256']}`\n\n"
            f"Build: https://github.com/{repository}/actions/runs/{promotion['run_id']}\n")


def release_notes(notes, promotion, repository):
    build_run = promotion.get("build_run_id", promotion["run_id"])
    return (f"{notes}\n\n---\nSHA-256 `{promotion['package_sha256']}` · tested in UAT from "
            f"https://github.com/{repository}/actions/runs/{build_run}\n")


def release_exists(tag, run=command):
    result = run("gh", "release", "view", tag, "--json", "tagName")
    if result.returncode == 0:
        return True
    if "release not found" in result.stderr.lower():
        return False
    raise ValueError(f"Could not look up release {tag}: {result.stderr.strip()}")


def checked(result, action):
    if result.returncode != 0:
        raise ValueError(f"{action} failed: {result.stderr.strip()}")
    return result


def assets(directory):
    return [str(directory / candidate.PACKAGE), str(directory / "SHA256SUMS.txt")]


def publish_uat(directory, promotion, repository, run=command):
    """The uat prerelease always holds the newest tester build; its tag moves with it."""
    if release_exists(UAT_RELEASE, run):
        checked(run("gh", "release", "delete", UAT_RELEASE, "--cleanup-tag", "--yes"),
                "Removing the previous UAT build")
    checked(run("gh", "release", "create", UAT_RELEASE, *assets(directory),
                "--target", promotion["commit"], "--prerelease", "--latest=false",
                "--title", f"UAT build {promotion['commit'][:7]}",
                "--notes", uat_notes(promotion, repository)), "Publishing the UAT build")


def publish_release(directory, promotion, repository, run=command):
    tag = promotion["ref"].removeprefix("refs/tags/")
    if release_exists(tag, run):
        raise ValueError(f"Release {tag} already exists. Published versions are never replaced: "
                         "check it on GitHub, and cut a new version if it is wrong")
    notes_file = directory / "release-notes.md"
    notes_file.write_text(release_notes(read_notes(directory), promotion, repository))
    checked(run("gh", "release", "create", tag, *assets(directory), "--verify-tag", "--latest",
                "--title", f"SoundMixir {tag}", "--notes-file", str(notes_file)),
            f"Publishing {tag}")
    return tag


def write_summary(stage, promotion, published):
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if not summary:
        return
    with open(summary, "a") as output:
        output.write(f"Delivered `{published}` ({stage}) from `{promotion['commit']}`, "
                     f"SHA-256 `{promotion['package_sha256']}`\n")


def main():
    directory = Path("dist")
    repository = os.environ["GITHUB_REPOSITORY"]
    stage, promotion = prepare(directory, os.environ["GITHUB_SHA"], os.environ["GITHUB_REF"],
                               os.environ["GITHUB_RUN_ID"], candidate.tree())
    if stage == "uat":
        publish_uat(directory, promotion, repository)
        published = UAT_RELEASE
    else:
        published = publish_release(directory, promotion, repository)
    print(f"Delivered {published} (SHA-256 {promotion['package_sha256']})")
    write_summary(stage, promotion, published)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, zipfile.BadZipFile,
            subprocess.CalledProcessError) as error:
        print(f"::error::Delivery failed: {error}", file=sys.stderr)
        sys.exit(1)
