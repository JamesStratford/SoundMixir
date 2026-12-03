"""Customer-facing release notes, written as the message of an annotated release tag.

The tag name is the version and each non-blank line of the message is a note
in the GitHub Release the tag publishes:

    git tag -a v1.06 <commit> -m "- Added a hold-to-play hotkey" -m "- Fixed the mic going silent after sleep"

Usage:
    changelog.py check TAG      Validate a local tag before pushing it.
    changelog.py for-tag TAG    Print the pushed tag's notes as JSON (release delivery).
"""
import json
import os
import re
import subprocess
import sys
import urllib.parse
import urllib.request

VERSION = re.compile(r"v\d+(?:\.\d+){1,3}")
SIGNATURE = re.compile(r"^-----BEGIN [A-Z ]*SIGNATURE-----$", re.MULTILINE)
MAX_LINES = 20
MAX_NOTES_CHARS = 1500
HOW_TO = 'Tag with notes, for example: git tag -a v1.06 <commit> -m "- Added ..." -m "- Fixed ..."'


class ChangelogError(ValueError):
    pass


def parse(tag, message):
    """Returns {"version", "notes"} for a release tag and its message, or raises ChangelogError."""
    if not VERSION.fullmatch(tag):
        raise ChangelogError(f"Release tag '{tag}' must look like v1.06 or v1.06.1")
    text = (message or "").replace("\r\n", "\n")
    if signature := SIGNATURE.search(text):
        text = text[:signature.start()]
    lines = [line.rstrip() for line in text.splitlines() if line.strip()]
    notes = "\n".join(lines)
    if not notes:
        raise ChangelogError(f"Tag {tag} has no release notes. {HOW_TO}")
    if len(lines) > MAX_LINES or len(notes) > MAX_NOTES_CHARS:
        raise ChangelogError(f"Keep the changelog to {MAX_LINES} lines and {MAX_NOTES_CHARS} characters")
    if any(ord(c) < 32 and c != "\n" for c in notes):
        raise ChangelogError("The changelog contains control characters")
    return {"version": tag, "notes": notes}


def local_tag_message(tag):
    ref = f"refs/tags/{tag}"
    try:
        kind = subprocess.check_output(["git", "cat-file", "-t", ref], text=True,
                                       stderr=subprocess.DEVNULL).strip()
    except subprocess.CalledProcessError:
        raise ChangelogError(f"No local tag {tag}. {HOW_TO}") from None
    if kind != "tag":
        raise ChangelogError(f"{tag} is a lightweight tag; releases need an annotated tag. {HOW_TO}")
    return subprocess.check_output(["git", "for-each-ref", "--format=%(contents)", ref], text=True)


def github_api(path, token):
    request = urllib.request.Request(f"https://api.github.com/{path}", headers={
        "Accept": "application/vnd.github+json",
        "Authorization": f"Bearer {token}",
        "X-GitHub-Api-Version": "2022-11-28",
    })
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)


def pushed_tag_message(repository, tag, request):
    ref = request(f"repos/{repository}/git/ref/tags/{urllib.parse.quote(tag)}")
    if ref["object"]["type"] != "tag":
        raise ChangelogError(f"{tag} is a lightweight tag; releases need an annotated tag. {HOW_TO}")
    return request(f"repos/{repository}/git/tags/{ref['object']['sha']}")["message"]


def main(argv):
    try:
        if len(argv) == 3 and argv[1] == "check":
            changelog = parse(argv[2], local_tag_message(argv[2]))
            print(f"Changelog {changelog['version']} is valid:\n{changelog['notes']}")
            return 0
        if len(argv) == 3 and argv[1] == "for-tag":
            token = os.environ["GH_TOKEN"]
            message = pushed_tag_message(os.environ["GITHUB_REPOSITORY"], argv[2],
                                         lambda path: github_api(path, token))
            print(json.dumps(parse(argv[2], message)))
            return 0
        print(__doc__, file=sys.stderr)
        return 2
    except ChangelogError as error:
        print(f"::error::{error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
