# CI/CD

Two repositories run the same pipeline:

| Repository | Remote | Holds | Delivers |
| --- | --- | --- | --- |
| `JamesStratford/SoundMixir-private` | `origin` | All development: feature branches, `dev`, `test`, `hotfix/*`, full history | `uat` prerelease for testers |
| `JamesStratford/SoundMixir` (public) | `public` | One squashed snapshot commit per release | `uat` release candidate, then the GitHub Releases users download |

Trunk-based delivery in the private repository. `dev` is where work lands.
`test` is a pointer you fast-forward to a `dev` commit when you want testers to have it:
that push builds the release once and publishes it as the private `uat` prerelease.
When a tested commit is ready to release, its tree is **published**: committed to the
public `dev` as one snapshot commit, without any of the private history. The public
repository then runs the same steps: `test` builds the snapshot, and an annotated version
tag publishes those exact bytes as a GitHub Release. Hotfixes are short-lived `hotfix/*`
branches cut from the released commit. Rollback re-pins an earlier public release; tags
never move.

```text
private (origin)
  feature PR ──► dev            (no CI: checked locally before merging)
                  │
     git push origin origin/dev:test ──► build ──► private `uat` prerelease (testers)
                                                     │ tested commit
publish: git commit-tree <tested>^{tree} -p public/dev ──► PR into public dev (rebase merge)
                                                     │
public (public)                                      ▼
     git push public public/dev:test ──► build ──► public `uat` release candidate
                                                     │
                       git tag -a v1.06 ──► same bytes ──► GitHub Release v1.06 (Latest)
     private tag published/v1.06 ──► the private commit v1.06 was made from

hotfix/v1.06.1 (private, from published/v1.06) ──push──► build ──► private `uat`
  snapshot -p v1.06 ──► public hotfix/v1.06.1 ──► build ──► tag v1.06.1 ──► Release v1.06.1
Rollback workflow (public) ──► pin v1.06 as Latest, withdraw the bad release ──► hotfix forward
```

Agents follow the step-by-step procedure, permissions and failure table in the
[`promote-and-release` skill](../.claude/skills/promote-and-release/SKILL.md); in short,
they push to `test`, push `hotfix/*`, publish, tag a release or roll back only when the
user asks.

The pipeline code is the same in both repositories and does not know which one it runs in.
A snapshot's tree is identical to the private commit it was made from, so the public build
compiles exactly the source testers had, though not necessarily byte-identical binaries.
The public release ships the bytes of the public build, which went through the public
`uat` candidate first.

| Event | Jobs | Delivers |
| --- | --- | --- |
| PR into `dev` | Nothing: checked locally before merging (below) | Nothing |
| PR into `hotfix/*` | **CI passed**: fmt, clippy, tests, pipeline script tests (Windows) | Nothing |
| Merge to `dev` | Nothing | Nothing |
| Push to `test` or `hotfix/*` | **Release x64**: checks, release build, package; **CI passed** | `uat` prerelease |
| Push of a `v*` tag | **Fetch the UAT-tested candidate**; **CI passed** | GitHub Release `v*`, marked Latest |
| **Actions → CI → Run workflow** on any other branch | **CI passed**: the same checks as a hotfix PR | Nothing |
| **Actions → Rollback → Run workflow** | Pin an earlier release, optionally withdraw one | Changes which release is Latest |

`CI passed` is the aggregate result for every event. Windows minutes bill at 2× on the
private repository (the public one runs free), so neither a PR into `dev` nor a merge to
`dev` runs CI, and `dev` requires no status check. Whoever merges into the private `dev`
runs the same checks locally first:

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
plus `SHA256SUMS.txt`. Releases are on the public repository's **Releases** page.
Private `uat` builds can only be downloaded by people with access to the private
repository.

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

1. Send the commit to testers (above) and try it from the private `uat` prerelease.
2. Publish that commit's tree to the public `dev` as one snapshot commit. Its parent is
   the public `dev` head, so nothing from the private history goes with it:

   ```sh
   git fetch origin && git fetch public
   source=<tested sha>          # from the private uat notes, or origin/test
   snapshot=$(git commit-tree "$source^{tree}" -p public/dev -m "SoundMixir 1.06")
   git diff --quiet "$source" "$snapshot" && git rev-list --count public/dev.."$snapshot"   # 1
   git push public "$snapshot":refs/heads/publish/v1.06
   gh pr create -R JamesStratford/SoundMixir --base dev --head publish/v1.06 \
     --title "SoundMixir 1.06" --body "Release snapshot."
   gh pr merge -R JamesStratford/SoundMixir publish/v1.06 --rebase --delete-branch
   ```

   The snapshot's author is the local `user.email`, which must be the GitHub noreply
   address. Merge with **rebase**, which keeps that author; a squash merge would let
   GitHub pick the author email.
3. Build the snapshot in the public repository:

   ```sh
   git fetch public
   git push public public/dev:test
   ```

   Its **Deliver to UAT** job publishes the public `uat` release candidate.
4. Tag the snapshot with the release notes as the tag message, check it, and push. Then
   record which private commit it came from:

   ```sh
   git tag -a v1.06 public/test -m "- Added a hold-to-play hotkey" -m "- Fixed ..."
   python scripts/changelog.py check v1.06
   git push public v1.06
   git tag published/v1.06 "$source"
   git push origin published/v1.06
   ```

5. The tag's CI run publishes the release. If a required reviewer is set on the public
   `release` environment, approve the **Deliver release** job; that approval is the sign-off.

Release tags live only in the public repository. Never push a `v*` tag to the private
one: its CI would publish a private release. The `published/*` tags there do not trigger
CI; they mark where each release came from, so the next release's notes are
`git log --first-parent published/v1.06..<sha>`.

### Contributions to the public repository

Public pull requests are not merged on `public`, because the next snapshot would overwrite
them. Port each one into a private feature PR, keeping the contributor as the commit
author (`git cherry-pick`, or `git am` on the PR's `.patch`). Then close the public PR,
saying the change ships in the next release. Add a
`Co-authored-by: Name <their-noreply@users.noreply.github.com>` line to the snapshot's
message (one `-m` per line) so GitHub credits them on the release commit.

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

1. In the private repository, `git switch -c hotfix/v1.06.1 published/v1.06`, commit the
   fix (or cherry-pick it from `dev`), and push to `origin`. The push builds and replaces
   the private `uat` prerelease, so testers get the fix on top of the released code.
2. After testing, publish the hotfix head as a snapshot whose parent is the public release
   commit, onto a public hotfix branch, which builds the public `uat` candidate:

   ```sh
   git fetch public
   snapshot=$(git commit-tree "hotfix/v1.06.1^{tree}" -p "v1.06^{commit}" -m "SoundMixir 1.06.1")
   git push public "$snapshot":refs/heads/hotfix/v1.06.1
   ```

3. When that run has delivered, tag it, push the tag, and record the source:
   `git tag -a v1.06.1 "$snapshot" -m "- Fixed ..."`, `git push public v1.06.1`,
   `git tag published/v1.06.1 hotfix/v1.06.1`, `git push origin published/v1.06.1`.
4. Open a private PR from `hotfix/v1.06.1` into `dev` so the fix is not lost (skip it if
   the fix was cherry-picked from `dev`), then delete the private branch after merge. The
   public hotfix branch never merges into public `dev`: the next snapshot already holds
   the fix, and the tag keeps the commit.

PRs into a `hotfix/*` branch run the same checks as PRs into `dev`. A hotfix push
replaces whatever `test` build testers had; move `test` again afterwards to put them
back on `dev`.

## Rollback

Tags are immutable, so a rollback never touches git. It changes which release users get:

1. In the **public** repository, **Actions → Rollback → Run workflow** (from `dev`), with
   `restore` set to the last good version, e.g. `v1.06`, and `withdraw` set to the bad
   one, e.g. `v1.07`. Or locally:
   `GH_REPO=JamesStratford/SoundMixir python scripts/rollback.py v1.06 --withdraw v1.07`.
   - `restore` becomes the repository's **Latest** release, which the README and
     `releases/latest` links point at.
   - `withdraw` becomes a prerelease whose notes start with a *Withdrawn* warning naming
     the version to use instead. Its tag and files stay, for the record.
2. Tell anyone who installed the bad version to download **Latest** again. SoundMixir has
   no auto-updater, so a rollback only changes what new downloads get. If the bad version
   installed the mic mixer, run **Uninstall** from that same version first (it restores
   the mic from its record in `%ProgramData%\SoundMixir\mic-install.json`), then install
   from the restored one.
3. Roll forward: fix on the private `dev` (or on a `hotfix/*` branch from the restored
   version's `published/*` tag) and publish and release a new version. The new release
   becomes Latest and ends the rollback.

Testers on `uat` roll back the same way the pipeline moves forward: revert the change on
`dev` and push `dev` to `test` again. `test` never moves backwards, in either repository.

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

These settings live in GitHub, not in YAML. Both repositories have them; rerun them as a
repository admin, for each, if they are ever lost.

```sh
repo=JamesStratford/SoundMixir-private   # then again with repo=JamesStratford/SoundMixir
```

A local checkout needs both remotes. The private one is `origin`. It fetches no tags,
because its old `v0.1.0` and `uat` tags clash with the public ones, except `published/*`:

```sh
git clone https://github.com/JamesStratford/SoundMixir-private.git SoundMixir && cd SoundMixir
git config remote.origin.tagOpt --no-tags
git config --add remote.origin.fetch '+refs/tags/published/*:refs/tags/published/*'
git remote add public https://github.com/JamesStratford/SoundMixir.git
git config user.email 84154265+JamesStratford@users.noreply.github.com
gh repo set-default JamesStratford/SoundMixir-private
git fetch origin && git fetch public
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
