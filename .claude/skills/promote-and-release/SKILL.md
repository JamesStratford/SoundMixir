---
name: promote-and-release
description: Send dev to testers, release a SoundMixir version, ship a hotfix, or roll back a bad release. Use when the user asks to promote, push to test or UAT, give testers a build, cut or tag a release, ship a version, write release notes or a changelog, hotfix a released version, roll back or withdraw a release, or when a test/hotfix/tag CI run, "Deliver to UAT", "Deliver release" or Rollback job failed. Covers who may do what, the exact commands, how to verify each step, and what each failure means.
---

# Promote and release

Reference: [docs/ci-cd.md](../../../docs/ci-cd.md) explains the pipeline and the repository
settings behind it. This skill is the procedure. The model in one picture:

```text
feature PR ──► dev                       fmt, clippy, tests; no delivery
dev commit ──git push──► test            release build ──► `uat` prerelease (testers)
UAT-delivered commit ──annotated v* tag──► same bytes ──► GitHub Release, marked Latest
release tag ──► hotfix/<version> branch  build ──► uat ──► v* tag ──► Release
bad release ──Rollback workflow──► earlier release pinned as Latest ──► hotfix forward
```

There are no promotion PRs. `test` is a pointer that only ever fast-forwards to a `dev`
commit. There are no `uat` or `release` branches: `uat` is an environment and a prerelease.

## Who may do what

| Action | What it changes | Agent may do it |
| --- | --- | --- |
| Merge a feature PR into `dev` | Nothing delivered | Yes, after fmt, clippy and the tests pass locally (PRs into `dev` run no CI; see AGENTS.md) |
| Push `dev` to `test` | Spends billed Windows minutes; replaces the `uat` prerelease testers use | **Only when the user asks** for a UAT/tester build |
| Push a `hotfix/*` branch | Same as above, from a release tag | **Only when the user asks** for a hotfix |
| Push a `v*` tag | Publishes a release and makes it Latest | **Only when the user explicitly asks to release**, with notes they approved |
| Run the Rollback workflow | Changes which release is Latest; withdraws one | **Only when the user explicitly asks to roll back**, naming or approving both versions |
| Move or delete a `v*` tag, force-push `test` | Blocked by rules; would rewrite history | **Never** |
| Change environments, rulesets, branch protection | Repository settings | Only when the user asks |

"Get it to testers" or "promote dev" means push to `test`. "Release", "ship it", "cut v1.07"
means a tag, and still needs the notes confirmed first. When unsure which, ask; the two
differ in who receives the build.

Pushes must come from the local checkout with the user's credentials. A push made inside
an Actions job with `GITHUB_TOKEN` does not trigger CI, so nothing would build.

## Send dev to testers (UAT)

1. Pick the commit, normally the `dev` head (`git fetch origin`; `git rev-parse origin/dev`).
2. Push it. Use the SHA, not a moving name, so you know exactly what you sent:

   ```sh
   git push origin <sha>:refs/heads/test
   ```

   A rejection saying the update is not a fast-forward means `test` holds a commit `dev`
   does not; do not force. Report it to the user.

3. Watch the run to the end:

   ```sh
   gh run list --workflow ci.yml --branch test --event push --limit 1 --json databaseId,headSha
   gh run watch <run-id> --exit-status
   gh run view <run-id> --json jobs --jq '.jobs[]|"\(.name): \(.conclusion)"'
   ```

   Done means **Release x64**, **CI passed** and **Deliver to UAT** all `success`. Report
   the delivery log line `Delivered uat (SHA-256 …)` and the `uat` release link
   (`gh release view uat --json url --jq .url`).

## Release

Only after the user asked to release and the build has been tried from `uat`.

1. Find the UAT-delivered commit to release. Usually `origin/test`, but if `test` moved
   since the user tested, use the SHA from the tested run.
2. Draft notes from what changed since the previous release and **show them to the user
   before tagging**:

   ```sh
   git tag -l 'v*' --sort=-v:refname | head -1          # previous release tag
   git log --first-parent --format='%s%n%b' <previous-tag>..<sha>
   ```

   Before the first release there is no previous tag; summarise `dev`'s history.
   Notes are for users: one change per line starting with `- `, no PR numbers, internal
   names or debugging details; at most 20 lines and 1,500 characters.
3. Pick the next version. Ask the user if the numbering is unclear (always for the first
   release); versions look like `v1.06`, hotfixes add a part, `v1.06.1`.
4. Tag, validate locally, push:

   ```sh
   git tag -a v1.07 <sha> -m "- Added …" -m "- Fixed …"
   python scripts/changelog.py check v1.07
   git push origin v1.07
   ```

   Use one `-m` per line, or `-F notes.txt`. Never a lightweight tag (`git tag v1.07`).
5. Watch the tag's run (`gh run list --workflow ci.yml --branch v1.07`). Done means
   **Fetch the UAT-tested candidate**, **CI passed** and **Deliver release** all `success`.
   If the `release` environment has a required reviewer, the run waits for the user's
   approval on **Deliver release**; tell them.

A wrong tag already pushed cannot be fixed by moving it. If its run failed, nothing was
published: fix the cause and release the next version number. If it published, roll back
(below) and release the next version.

## Hotfix

Use when users need a fix and `dev` holds work that must not ship yet.

```sh
git fetch origin --tags
git switch -c hotfix/v1.06.1 v1.06
# commit the fix (or cherry-pick it from dev)
git push -u origin hotfix/v1.06.1        # builds and replaces the uat prerelease
```

Then the release steps above with tag `v1.06.1` on the hotfix head, and a PR from
`hotfix/v1.06.1` into `dev` so the fix is not lost (skip if it was cherry-picked from
`dev`). A hotfix build replaces the `test` build testers had; tell the user, and push `dev`
to `test` again afterwards if they want testers back on `dev`. Delete the hotfix branch
only after its PR merged.

## Rollback

Only when the user asks. Confirm the version to restore (the last good, published one) and
the version to withdraw.

```sh
gh workflow run rollback.yml --ref dev -f restore=v1.06 -f withdraw=v1.07
gh run list --workflow rollback.yml --limit 1 --json databaseId
gh run watch <run-id> --exit-status
gh release list --limit 5        # v1.06 shows Latest; v1.07 shows Pre-release
```

The run waits for approval if the `release` environment has a required reviewer; tell the
user. Then tell them to have users of the bad version download **Latest** again, and to
**Uninstall** the mic mixer from the bad version first if it installed it. A rollback is
not the fix: follow up with a hotfix or a new release from `dev`, which becomes Latest.

## Failures and what they mean

| Message or symptom | Cause | Action |
| --- | --- | --- |
| `test` run: **CI passed** or **Release x64** failed, nothing delivered | The commit's fmt, clippy, tests or release build failed | Testers keep their previous build; fix on `dev` and push the fix to `test` |
| Push to `test` rejected: not a fast-forward | `test` holds commits `dev` lacks | Do not force; report to the user |
| `test is at …, which is not on dev` | Something other than a `dev` commit was pushed | Push a `dev` commit; report how it happened |
| `has not finished its UAT delivery yet` | Tag pushed before the build delivered | Wait for **Deliver to UAT**, then **Re-run failed jobs** on the tag run |
| `was never built on test or hotfix/*` | Tagged a commit testers never had | Push that commit to `test`, wait for delivery, re-run the tag run |
| `No build of this commit passed` | Its build failed | Fix on `dev`, deliver the fix, release a new version |
| `lightweight tag` / `no release notes` | Tag made without `-a` or with an empty message | Nothing published, but the ruleset keeps the tag, so that version is used up; tell the user and tag the next version properly. `changelog.py check` before pushing prevents this |
| `Tag … now points at …` | Tag moved after the run started | Should be impossible with the ruleset; report it |
| `Release … already exists` | That version was already published | Nothing changed; if it is wrong, roll back and cut a new version |
| Artifact expired | Build older than 90 days | Push a new commit to `test` and release that |
| Rollback: `not a published release` | `restore` is a draft, prerelease or withdrawn version | Pick an earlier good version with the user |
| Deployment blocked by environment protection rules | The run's ref is not allowed in that environment | Check the environment policies in docs/ci-cd.md "Repository setup" |

Re-running: **Re-run failed jobs** on the same run reuses the same build; **Actions → CI →
Run workflow** on a tag re-delivers it. A later run never swaps the bytes, because
releases always take the first successful build of the commit.

## Changing the pipeline

Code: `.github/workflows/ci.yml`, `.github/workflows/rollback.yml`, `scripts/candidate.py`
(build, source guard, release selection), `scripts/changelog.py` (tag notes),
`scripts/deliver.py` (publishing), `scripts/rollback.py`. `candidate.py` finds the UAT job by
the name `Deliver to UAT`; renaming it breaks releases. Run
`python -m unittest discover -s tests -p "test_*.py"` after changes, update `docs/ci-cd.md`
and this skill, and remember that only a real `test` push, tag and rollback exercise the
GitHub side.
