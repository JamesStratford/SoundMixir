# CI/CD

Trunk-based delivery. `dev` is where work lands.
`test` is a pointer you fast-forward to a `dev` commit when you want testers to have it:
that push builds the release once and publishes it as the `uat` prerelease. A version
tag on a UAT-delivered commit publishes those exact bytes as a GitHub Release. Hotfixes
are short-lived `hotfix/*` branches cut from a release tag. Rollback re-pins an earlier
release; tags never move.

```text
feature PR ──► dev            (no CI: checked locally before merging)
                │
   git push origin origin/dev:test ──► build ──► `uat` prerelease (testers)
                                         │
                       git tag -a v1.06 ──► same bytes ──► GitHub Release v1.06 (Latest)
hotfix/v1.06.1 (from tag v1.06) ──push──► build ──► `uat` ──tag v1.06.1──► Release v1.06.1
Rollback workflow ──► pin v1.06 as Latest, withdraw the bad release ──► then hotfix forward
```

Agents follow the step-by-step procedure, permissions and failure table in the
[`promote-and-release` skill](../.claude/skills/promote-and-release/SKILL.md); in short,
they push to `test`, push `hotfix/*`, tag a release or roll back only when the user asks.

| Event | Jobs | Delivers |
| --- | --- | --- |
| PR into `dev` | Nothing: checked locally before merging (below) | Nothing |
| PR into `hotfix/*` | **CI passed**: fmt, clippy, tests, pipeline script tests (Windows) | Nothing |
| Merge to `dev` | Nothing | Nothing |
| Push to `test` or `hotfix/*` | **Release x64**: checks, release build, package; **CI passed** | `uat` prerelease |
| Push of a `v*` tag | **Fetch the UAT-tested candidate**; **CI passed** | GitHub Release `v*`, marked Latest |
| **Actions → CI → Run workflow** on any other branch | **CI passed**: the same checks as a hotfix PR | Nothing |
| **Actions → Rollback → Run workflow** | Pin an earlier release, optionally withdraw one | Changes which release is Latest |

`CI passed` is the aggregate result for every event. Windows minutes bill at 2× on this
private repository, so neither a PR into `dev` nor a merge to `dev` runs CI, and `dev`
requires no status check. Whoever merges into `dev` runs the same checks locally first:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python -m unittest discover -s tests -p 'test_*.py'
```

The safety net is the push to `test`: it runs these checks again before it builds, and
delivers nothing if they fail, so a broken `dev` commit never reaches testers. It is found
there instead of at its PR. To have CI check a branch without pushing to `test`, run the
CI workflow by hand on it.

The Rust version is pinned in `rust-toolchain.toml` and in `ci.yml` (keep them equal), so
CI checks with exactly the compiler developers use and a new Rust release cannot fail
`clippy -D warnings` on its own. Bump both in one PR, fixing any new lints in it.

## What ships

One zip, `soundmixir-windows-x64.zip`, holding `SoundMixir.exe`,
`soundmixir-mic-setup.exe` and `soundmixir_mic_apo.dll` side by side (the app finds the
other two next to itself), with `LICENSE.txt` and `THIRD_PARTY_NOTICES.txt` beside them,
plus `SHA256SUMS.txt`. Releases are on the repository's
**Releases** page; only people with access to this private repository can download them.

The version is the tag name and nothing else: `Cargo.toml`'s `version` is not bumped and
is not read by the pipeline, because the build is made on `test` before any tag exists.

## Sending dev to testers

```sh
git fetch origin
git push origin origin/dev:test
```

That is all. `test` only ever fast-forwards to a commit already on `dev`; the build
refuses anything else before spending Windows time, and the push itself is refused
unless it is a fast-forward. The push run is the gate: it runs the checks and the release
build, and delivers only when `CI passed`. A commit whose run fails leaves testers on
their previous build, and a release only ever takes a build that delivered. There is
never anything to merge back into `dev`. To send an older `dev` commit instead, push that
SHA: `git push origin <sha>:test` (it must still be ahead of `test`).

When the run's **Deliver to UAT** job finishes, the **uat** prerelease holds the build;
its notes show the commit and checksum. Each delivery replaces it.

## Releasing

1. Send the commit to testers (above) and try it from the `uat` prerelease.
2. Tag that commit with the release notes as the tag message, check it, and push:

   ```sh
   git fetch origin
   git tag -a v1.06 origin/test -m "- Added a hold-to-play hotkey" -m "- Fixed ..."
   python scripts/changelog.py check v1.06
   git push origin v1.06
   ```

   Tag `origin/test` only if it still points at the build you tested; otherwise use
   that build's SHA from the `uat` notes or its run summary.
3. The tag's CI run publishes the release. If a required reviewer is set on the `release`
   environment, approve the **Deliver release** job; that approval is the UAT sign-off.

Versions look like `v1.06`; a hotfix adds a part, `v1.06.1`.

The release run fails, before anything is published, when:

- the tag is lightweight, or not named like `v1.06` or `v1.06.1`;
- its notes are empty, longer than 20 lines or 1,500 characters, or contain control characters;
- the tagged commit was never built on `test` or `hotfix/*`, its build failed, or the
  build has not yet finished **Deliver to UAT** (only bytes testers had can ship);
- the build artifact has expired (90 days) or no longer matches its recorded tree,
  commit, run and checksums;
- the tag was moved to another commit after the run started;
- a release with that version already exists.

A failed release can be retried with **Re-run failed jobs**, or with **Actions → CI →
Run workflow** on the tag. Never move or delete a pushed release tag; cut a new version.

Write notes for users: one change per line, no internal details. They become the body
of the GitHub Release, followed by the checksum and a link to the UAT build.

## Hotfixes

Use a hotfix when `dev` holds work that must not reach users yet.

1. `git switch -c hotfix/v1.06.1 v1.06`, commit the fix (or cherry-pick it from `dev`),
   push. The push builds and replaces the `uat` prerelease, so testers get the fix on top
   of the released code.
2. After testing, tag the hotfix branch head: `git tag -a v1.06.1 <commit> -m "- Fixed ..."`
   and push the tag.
3. Open a PR from `hotfix/v1.06.1` into `dev` so the fix is not lost (skip it if the fix
   was cherry-picked from `dev`), then delete the branch after merge.

PRs into a `hotfix/*` branch run the same checks as PRs into `dev`. A hotfix push
replaces whatever `test` build testers had; move `test` again afterwards to put them
back on `dev`.

## Rollback

Tags are immutable, so a rollback never touches git. It changes which release users get:

1. **Actions → Rollback → Run workflow** (from `dev`), with `restore` set to the last good
   version, e.g. `v1.06`, and `withdraw` set to the bad one, e.g. `v1.07`. Or locally:
   `python scripts/rollback.py v1.06 --withdraw v1.07`.
   - `restore` becomes the repository's **Latest** release, which the README and
     `releases/latest` links point at.
   - `withdraw` becomes a prerelease whose notes start with a *Withdrawn* warning naming
     the version to use instead. Its tag and files stay, for the record.
2. Tell anyone who installed the bad version to download **Latest** again. SoundMixir has
   no auto-updater, so a rollback only changes what new downloads get. If the bad version
   installed the mic mixer, run **Uninstall** from that same version first (it restores
   the mic from its record in `%ProgramData%\SoundMixir\mic-install.json`), then install
   from the restored one.
3. Roll forward: fix on `dev` (or on a `hotfix/*` branch from the restored tag) and
   release a new version. The new release becomes Latest and ends the rollback.

Testers on `uat` roll back the same way the pipeline moves forward: revert the change on
`dev` and push `dev` to `test` again. `test` never moves backwards.

## Build once, release the same bytes

The `test`/`hotfix/*` push build writes the `candidate` artifact: the zip,
`SHA256SUMS.txt`, `build.json` (source tree, commit, ref, run, release configuration,
checksum) and `promotion.json`, the receipt for its UAT delivery. The delivery job
verifies the receipt, tree, zip contents and checksum before publishing.

A release run (`scripts/candidate.py release`) selects the **first** successful
`test`/`hotfix/*` build of the tagged commit, so a later re-run can never swap the
tested binary. It requires that run's **Deliver to UAT** job to have succeeded,
downloads its artifact, checks the source tree, commit, run and checksum, and writes a
release receipt that also records the build run and the UAT delivery time. Build
artifacts live 90 days; a commit older than that must be rebuilt with a new commit
before it can be released.

## Repository setup

These settings live in GitHub, not in YAML. They were applied when this pipeline was
added; rerun them as a repository admin if they are ever lost.

```sh
repo=JamesStratford/SoundMixir
```

1. **Environments.** `uat` deploys from branches `test` and `hotfix/*`. `release` deploys
   from tags `v*`, and from `dev` for the Rollback workflow (CI never delivers from `dev`).
   Optionally add yourself as a required reviewer on `release` to make the UAT sign-off
   and every rollback an explicit approval.

   ```sh
   for env in uat release; do
     gh api -X PUT repos/$repo/environments/$env --input - <<'JSON'
   {"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
   JSON
   done
   gh api -X POST repos/$repo/environments/uat/deployment-branch-policies -f name=test -f type=branch
   gh api -X POST repos/$repo/environments/uat/deployment-branch-policies -f name='hotfix/*' -f type=branch
   gh api -X POST repos/$repo/environments/release/deployment-branch-policies -f name='v*' -f type=tag
   gh api -X POST repos/$repo/environments/release/deployment-branch-policies -f name=dev -f type=branch
   ```

2. **`test` takes fast-forward pushes.** No pull-request requirement and no required status
   check; force pushes and deletion stay blocked. The push run checks the commit itself
   before delivering.

   ```sh
   gh api -X DELETE repos/$repo/branches/test/protection/required_pull_request_reviews
   ```

3. **Release tags are immutable.** A tag ruleset for `refs/tags/v*` blocks update and deletion:

   ```sh
   gh api -X POST repos/$repo/rulesets --input - <<'JSON'
   {"name": "Release tags", "target": "tag", "enforcement": "active",
    "conditions": {"ref_name": {"include": ["refs/tags/v*"], "exclude": []}},
    "rules": [{"type": "update"}, {"type": "deletion"}]}
   JSON
   ```

4. **Branch protection on `dev`.** Pull requests only, with no required status check:
   PRs into `dev` don't run CI. If `CI passed` was required, remove it:

   ```sh
   gh api -X DELETE repos/$repo/branches/dev/protection/required_status_checks
   ```

5. **Retired.** The `uat` and `release` branches and promotion PRs are gone; `uat` is now
   an environment and a prerelease, not a branch.

The workflows need no secrets: delivery uses the run's own `GITHUB_TOKEN`, which gets
`contents: write` only in the delivery and rollback jobs.
