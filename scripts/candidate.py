"""Build a SoundMixir candidate once on test or hotfix/*, then release those exact bytes from a tag.

`test` only fast-forwards to commits already on `dev`; moving it is what asks for a build.

Usage:
    candidate.py source    Before building, refuse a test commit that is not on dev.
    candidate.py build     Package dist/ from this test or hotfix/* push build (UAT delivery).
    candidate.py release   On a v* tag, fetch the tagged commit's UAT-delivered candidate.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import zipfile

PACKAGE = "soundmixir-windows-x64.zip"
# The app looks for the setup tool and the mixer DLL next to itself, so they ship together.
BINARIES = ("SoundMixir.exe", "soundmixir-mic-setup.exe", "soundmixir_mic_apo.dll")
BUILD_DIRECTORY = Path("target/release")
# Shipped beside the binaries: SoundMixir's GPLv3 licence, and the notices the bundled crates' licences require.
LEGAL_DOCUMENTS = ("LICENSE.txt", "THIRD_PARTY_NOTICES.txt")
LEGAL_DIRECTORY = Path(__file__).resolve().parents[1]
PACKAGE_CONTENTS = BINARIES + LEGAL_DOCUMENTS
CONFIGURATION = "release|x86_64-pc-windows-msvc"
MAX_PACKAGE_BYTES = 64 * 1024 * 1024
BUILD_SCHEMA = 1
TRUNK = "dev"
UAT_BRANCH = "test"
HOTFIX_PREFIX = "hotfix/"
RELEASE_TAG = re.compile(r"v\d+(?:\.\d+){1,3}")
WORKFLOW_PATH = ".github/workflows/ci.yml"
UAT_DELIVERY_JOB = "Deliver to UAT"


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def api(path):
    return json.loads(command("gh", "api", path))


def tree():
    return command("git", "rev-parse", "HEAD^{tree}")


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def is_build_branch(branch):
    return branch == UAT_BRANCH or (branch.startswith(HOTFIX_PREFIX) and len(branch) > len(HOTFIX_PREFIX))


def is_build_ref(ref):
    return ref.startswith("refs/heads/") and is_build_branch(ref.removeprefix("refs/heads/"))


def is_release_ref(ref):
    return ref.startswith("refs/tags/") and bool(RELEASE_TAG.fullmatch(ref.removeprefix("refs/tags/")))


def require_build_ref(ref):
    if not is_build_ref(ref):
        raise ValueError(f"Candidates are built only on {UAT_BRANCH} or {HOTFIX_PREFIX}* pushes, not {ref}")


def require_release_ref(ref):
    if not is_release_ref(ref):
        raise ValueError(f"Releases are cut from tags like v1.06 or v1.06.1, not {ref}")


def verify(directory, expected_tree):
    """Checks build.json and SHA256SUMS.txt against the package; returns its digest."""
    build = json.loads((directory / "build.json").read_text(encoding="utf-8-sig"))
    if (build.get("schema") != BUILD_SCHEMA or build.get("tree") != expected_tree
            or build.get("configuration") != CONFIGURATION):
        raise ValueError("Candidate source tree or release provenance does not match")
    package = directory / PACKAGE
    size = package.stat().st_size
    digest = sha256(package)
    checksum = (directory / "SHA256SUMS.txt").read_text(encoding="utf-8-sig").splitlines()
    if (not 0 < size <= MAX_PACKAGE_BYTES or build.get("package_sha256") != digest
            or checksum != [f"{digest}  {PACKAGE}"]):
        raise ValueError("Candidate package checksum or size is invalid")
    with zipfile.ZipFile(package) as archive:
        if sorted(archive.namelist()) != sorted(PACKAGE_CONTENTS):
            raise ValueError(f"Candidate package must hold exactly {', '.join(PACKAGE_CONTENTS)}")
    return digest


def require_on_trunk(repository, commit, ref, request=api):
    """test must only fast-forward to dev commits, so it never needs merging back."""
    if ref != f"refs/heads/{UAT_BRANCH}":
        return
    status = request(f"repos/{repository}/compare/{TRUNK}...{commit}")["status"]
    if status not in ("behind", "identical"):
        raise ValueError(f"{UAT_BRANCH} is at {commit}, which is not on {TRUNK}. Move it only with "
                         f"`git push origin origin/{TRUNK}:{UAT_BRANCH}`; send changes through {TRUNK}")


def select_build_run(repository, commit, request=api):
    """The first successful test/hotfix push build of `commit`; a later run never replaces it."""
    runs = []
    page = 1
    while True:
        data = request(f"repos/{repository}/actions/workflows/ci.yml/runs"
                       f"?head_sha={commit}&per_page=100&page={page}")
        runs.extend(data["workflow_runs"])
        if len(data["workflow_runs"]) < 100:
            break
        page += 1
        if page > 10:
            raise ValueError("Too many CI runs for this commit; cannot select a build unambiguously")
    builds = [run for run in runs if run["event"] in ("push", "workflow_dispatch")
              and run["head_sha"] == commit and is_build_branch(run["head_branch"])
              and run["head_repository"]["full_name"] == repository
              and run["path"] == WORKFLOW_PATH]
    if not builds:
        raise ValueError(f"{commit} was never built on {UAT_BRANCH} or {HOTFIX_PREFIX}*; "
                         "tag a commit that CI built and delivered to UAT")
    succeeded = [run for run in builds if run["status"] == "completed" and run["conclusion"] == "success"]
    if not succeeded:
        if any(run["status"] != "completed" for run in builds):
            raise ValueError("The build of this commit has not finished its UAT delivery yet; "
                             "release after testers have it")
        raise ValueError("No build of this commit passed; fix it on dev or the hotfix branch and tag the fix")
    return min(succeeded, key=lambda run: run["id"])


def uat_delivery(repository, run_id, request=api):
    """The successful UAT delivery job of the build run: testers had these exact bytes."""
    jobs = request(f"repos/{repository}/actions/runs/{run_id}/jobs?per_page=100")["jobs"]
    delivered = [job for job in jobs if job["name"] == UAT_DELIVERY_JOB and job["conclusion"] == "success"]
    if len(delivered) != 1:
        raise ValueError(f"Build run {run_id} did not deliver to UAT; only UAT-tested builds can be released")
    return delivered[0]


def verify_build(build, run, commit):
    if (build.get("commit") != commit or build.get("run_id") != str(run["id"])
            or build.get("ref") != f"refs/heads/{run['head_branch']}"):
        raise ValueError("Candidate build provenance does not match the selected build run")


def receipt(stage, commit, ref, run_id, expected_tree, digest, **extra):
    return dict(stage=stage, commit=commit, ref=ref, run_id=str(run_id), tree=expected_tree,
                package_sha256=digest, **extra)


def write_package(directory, binaries_directory):
    missing = [name for name in BINARIES if not (binaries_directory / name).is_file()]
    if missing:
        raise ValueError(f"The release build did not produce {', '.join(missing)}")
    missing = [name for name in LEGAL_DOCUMENTS if not (LEGAL_DIRECTORY / name).is_file()]
    if missing:
        raise ValueError(f"The repository is missing {', '.join(missing)}, which must ship with the app")
    with zipfile.ZipFile(directory / PACKAGE, "w", zipfile.ZIP_DEFLATED) as archive:
        for name in BINARIES:
            archive.write(binaries_directory / name, name)
        for name in LEGAL_DOCUMENTS:
            archive.write(LEGAL_DIRECTORY / name, name)


def package_build(directory, commit, ref, run_id, expected_tree, binaries_directory=BUILD_DIRECTORY):
    require_build_ref(ref)
    write_package(directory, binaries_directory)
    digest = sha256(directory / PACKAGE)
    build = dict(schema=BUILD_SCHEMA, tree=expected_tree, commit=commit, ref=ref, run_id=str(run_id),
                 configuration=CONFIGURATION, package_sha256=digest)
    (directory / "build.json").write_text(json.dumps(build, indent=2) + "\n")
    (directory / "SHA256SUMS.txt").write_text(f"{digest}  {PACKAGE}\n")
    verify(directory, expected_tree)
    return receipt("uat", commit, ref, run_id, expected_tree, digest)


def fetch_release(directory, repository, commit, ref, run_id, expected_tree, request=api):
    require_release_ref(ref)
    run = select_build_run(repository, commit, request)
    delivery = uat_delivery(repository, run["id"], request)
    command("gh", "run", "download", str(run["id"]), "--repo", repository,
            "--name", "candidate", "--dir", str(directory))
    digest = verify(directory, expected_tree)
    verify_build(json.loads((directory / "build.json").read_text()), run, commit)
    return receipt("release", commit, ref, run_id, expected_tree, digest,
                   build_run_id=str(run["id"]), uat_delivered_at=delivery["completed_at"])


def write_summary(directory, repository, promotion):
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if not summary:
        return
    build = json.loads((directory / "build.json").read_text())
    with open(summary, "a") as output:
        output.write(f"Candidate SHA-256: `{promotion['package_sha256']}`\n\n"
                     f"Source tree: `{promotion['tree']}`\n\n"
                     f"Original build: https://github.com/{repository}/actions/runs/{build['run_id']}\n")
        if "uat_delivered_at" in promotion:
            output.write(f"\nDelivered to UAT at {promotion['uat_delivered_at']}\n")


def main():
    directory = Path("dist")
    repository = os.environ["GITHUB_REPOSITORY"]
    location = dict(commit=os.environ["GITHUB_SHA"], ref=os.environ["GITHUB_REF"],
                    run_id=os.environ["GITHUB_RUN_ID"], expected_tree=tree())
    if sys.argv[1:] == ["source"]:
        require_build_ref(location["ref"])
        require_on_trunk(repository, location["commit"], location["ref"])
        return
    directory.mkdir(exist_ok=True)
    if sys.argv[1:] == ["build"]:
        promotion = package_build(directory, **location)
    elif sys.argv[1:] == ["release"]:
        promotion = fetch_release(directory, repository, **location)
    else:
        raise ValueError("Expected source, build or release")
    (directory / "promotion.json").write_text(json.dumps(promotion, indent=2) + "\n")
    write_summary(directory, repository, promotion)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, zipfile.BadZipFile,
            subprocess.CalledProcessError) as error:
        print(f"Candidate validation failed: {error}", file=sys.stderr)
        sys.exit(1)
