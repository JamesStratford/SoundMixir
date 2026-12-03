"""Roll customers back to an earlier release without touching any tag.

Release tags are immutable, so a rollback never moves or deletes one. It pins an earlier
published release as GitHub's Latest (what the README and download links point at) and,
optionally, withdraws the bad one: it becomes a prerelease whose notes start with a
warning, so nobody picks it by mistake. The fix then ships as a new version, which
becomes Latest again.

Usage:
    rollback.py RESTORE [--withdraw BAD]
"""
import argparse
import json
import subprocess
import sys

from changelog import VERSION

WITHDRAWN_MARK = "> [!CAUTION]\n> Withdrawn:"


def command(*args):
    return subprocess.run(args, text=True, capture_output=True)


def checked(result, action):
    if result.returncode != 0:
        raise ValueError(f"{action} failed: {result.stderr.strip()}")
    return result


def require_version(tag):
    if not VERSION.fullmatch(tag):
        raise ValueError(f"'{tag}' is not a release version like v1.06 or v1.06.1")


def view(tag, run):
    result = checked(run("gh", "release", "view", tag, "--json", "tagName,isDraft,isPrerelease,body"),
                     f"Looking up release {tag}")
    return json.loads(result.stdout)


def withdrawn_body(body, bad, restore):
    if body.startswith(WITHDRAWN_MARK):
        return body
    return (f"{WITHDRAWN_MARK} rolled back to {restore}. Use {restore} or a newer release.\n\n{body}")


def rollback(restore, bad=None, run=command):
    """Pins `restore` as Latest; withdraws `bad` if given. Returns what changed, for the log."""
    require_version(restore)
    if bad is not None:
        require_version(bad)
        if bad == restore:
            raise ValueError("The release to restore and the one to withdraw must differ")
    target = view(restore, run)
    if target["isDraft"] or target["isPrerelease"]:
        raise ValueError(f"{restore} is not a published release; pick a version customers had")
    changes = []
    if bad is not None:
        withdrawn = view(bad, run)
        checked(run("gh", "release", "edit", bad, "--prerelease", "--latest=false",
                    "--notes", withdrawn_body(withdrawn["body"] or "", bad, restore)),
                f"Withdrawing {bad}")
        changes.append(f"withdrew {bad}")
    checked(run("gh", "release", "edit", restore, "--latest"), f"Pinning {restore} as Latest")
    changes.append(f"pinned {restore} as Latest")
    return changes


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("restore", help="the earlier release customers should get, e.g. v1.06")
    parser.add_argument("--withdraw", help="the bad release to mark withdrawn, e.g. v1.07")
    arguments = parser.parse_args(argv)
    try:
        changes = rollback(arguments.restore, arguments.withdraw or None)
    except ValueError as error:
        print(f"::error::Rollback failed: {error}", file=sys.stderr)
        return 1
    print("Rollback: " + "; ".join(changes))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
