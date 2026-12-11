---
name: promote-and-release
description: Send dev to testers, publish a release to the public repo, release a SoundMixir version, ship a hotfix, or roll back a bad release. Use when the user asks to promote, push to test or UAT, give testers a build, publish or open-source a version, cut or tag a release, ship a version, write release notes or a changelog, hotfix a released version, roll back or withdraw a release, port a public pull request, or when a test/hotfix/tag CI run, "Deliver to UAT", "Deliver release" or Rollback job failed. Covers who may do what, the exact commands, how to verify each step, and what each failure means.
---

# Promote and release

Reference: [docs/ci-cd.md](../../../docs/ci-cd.md) explains the pipeline and the repository
settings behind it. This skill is the procedure. The model in one picture:

```text
private repo (origin): all development
  feature PR ──► dev                       fmt, clippy, tests locally; no delivery
  dev commit ──git push──► test            release build ──► private `uat` (testers)
public repo (public): one squashed snapshot commit per release
  tested commit's tree ──commit-tree──► PR into public dev (rebase merge)
  public dev ──git push──► test            release build ──► public `uat` candidate
  UAT-delivered snapshot ──annotated v* tag──► same bytes ──► GitHub Release, Latest
  source commit ──► private tag published/<version>
hotfix: private hotfix/<version> from published/<tag> ──► snapshot -p <tag> ──► public hotfix/<version> ──► tag
bad release ──Rollback workflow (public)──► earlier release pinned as Latest ──► hotfix forward
```

There are no promotion PRs. `test` is a pointer that only ever fast-forwards to a `dev`
commit, in each repository. There are no `uat` or `release` branches: `uat` is an
environment and a prerelease.

**The two histories never meet.** The only thing ever pushed to `public` is a commit made
by `git commit-tree` whose parent is already on `public`. Never push a private branch,
commit or tag there, never `git merge`/`git pull` across the remotes, and never push a
`v*` tag to `origin` (its CI would publish a private release).

## Who may do what

| Action | What it changes | Agent may do it |
| --- | --- | --- |
| Merge a feature PR into private `dev` | Nothing delivered | Yes, after fmt, clippy and the tests pass locally (PRs into `dev` run no CI; see AGENTS.md) |
| Push private `dev` to `test` | Spends billed Windows minutes; replaces the private `uat` prerelease testers use | **Only when the user asks** for a UAT/tester build |
| Push a private `hotfix/*` branch | Same as above, from a released commit | **Only when the user asks** for a hotfix |
| Publish a snapshot to `public` (PR, `test`, `hotfix/*`) | Makes that code public; replaces the public `uat` candidate | **Only when the user explicitly asks to release or publish** |
| Push a `v*` tag to `public` | Publishes a release and makes it Latest | **Only when the user explicitly asks to release**, with notes they approved |
| Push a `published/*` tag to `origin` | Records a release's source; no CI | Yes, right after its release tag |
| Run the Rollback workflow (public) | Changes which release is Latest; withdraws one | **Only when the user explicitly asks to roll back**, naming or approving both versions |
| Move or delete a `v*` tag, force-push `test` | Blocked by rules; would rewrite history | **Never** |
| Change environments, rulesets, branch protection | Repository settings | Only when the user asks |

"Get it to testers" or "promote dev" means push private `dev` to private `test`. "Release",
"ship it", "cut v1.07" means publish and tag, and still needs the notes confirmed first.
When unsure which, ask; the two differ in who receives the build, and publishing cannot
be undone.

Pushes must come from the local checkout with the user's credentials. A push made inside
an Actions job with `GITHUB_TOKEN` does not trigger CI, so nothing would build.

First check the remotes: `git remote -v` must show `origin` → `SoundMixir-private` and
`public` → `SoundMixir`. If not, set them up as in docs/ci-cd.md "Repository setup", or
ask the user.

## Send dev to testers (UAT, private)

1. Pick the commit, normally the `dev` head (`git fetch origin`; `git rev-parse origin/dev`).
2. Push it. Use the SHA, not a moving name, so you know exactly what you sent:

   ```sh
   git push origin <sha>:refs/heads/test
   ```

   A rejection saying the update is not a fast-forward means `test` holds a commit `dev`
   does not; do not force. Report it to the user.

3. Watch the run to the end:

   ```sh
   gh run list -R JamesStratford/SoundMixir-private --workflow ci.yml --branch test --event push --limit 1 --json databaseId,headSha
   gh run watch -R JamesStratford/SoundMixir-private <run-id> --exit-status
   gh run view -R JamesStratford/SoundMixir-private <run-id> --json jobs --jq '.jobs[]|"\(.name): \(.conclusion)"'
   ```

   Done means **Release x64**, **CI passed** and **Deliver to UAT** all `success`. Report
   the delivery log line `Delivered uat (SHA-256 …)` and the `uat` release link
   (`gh release view uat -R JamesStratford/SoundMixir-private --json url --jq .url`).

## Release (publish to the public repository, then tag)

Only after the user asked to release and the build has been tried from the private `uat`.
Pass `-R JamesStratford/SoundMixir` to every `gh` command from here on.

1. Find the private commit to release (`source`). Usually `origin/test`, but if `test`
   moved since the user tested, use the SHA from the tested run.
2. Draft notes from what changed since the previous release and **show them to the user
   before publishing**:

   ```sh
   git fetch origin && git fetch public
   git tag -l 'published/*' --sort=-v:refname | head -1   # previous release's source
   git log --first-parent --format='%s%n%b' <previous published tag>..<source>
   ```

   Notes are for users: one change per line starting with `- `, no PR numbers, internal
   names or debugging details; at most 20 lines and 1,500 characters.
3. Pick the next version. Ask the user if the numbering is unclear; versions look like
   `v1.06`, hotfixes add a part, `v1.06.1`.
4. Make the snapshot and check it before anything is pushed:

   ```sh
   git config user.email          # must be the GitHub noreply address
   snapshot=$(git commit-tree "<source>^{tree}" -p public/dev -m "SoundMixir 1.07")
   git diff --quiet <source> "$snapshot" && echo same-tree
   git rev-list --count public/dev.."$snapshot"   # must print 1
   ```

   If ported public PRs are in this release, add one
   `-m "Co-authored-by: Name <email>"` per contributor.
5. Land it on public `dev` through a PR, merged with **rebase** (keeps the author; squash
   would let GitHub choose the author email):

   ```sh
   git push public "$snapshot":refs/heads/publish/v1.07
   gh pr create -R JamesStratford/SoundMixir --base dev --head publish/v1.07 --title "SoundMixir 1.07" --body "Release snapshot."
   gh pr merge -R JamesStratford/SoundMixir publish/v1.07 --rebase --delete-branch
   git fetch public
   git diff --quiet <source> public/dev && echo published
   ```

6. Build it in public: `git push public <public/dev sha>:refs/heads/test`, then watch that
   run as in the UAT section (with `-R JamesStratford/SoundMixir`) until **Deliver to UAT**
   succeeds.
7. Tag the snapshot, validate locally, push; then record the source:

   ```sh
   git tag -a v1.07 <public/dev sha> -m "- Added …" -m "- Fixed …"
   python scripts/changelog.py check v1.07
   git push public v1.07
   git tag published/v1.07 <source>
   git push origin published/v1.07
   ```

   Use one `-m` per line, or `-F notes.txt`. Never a lightweight tag (`git tag v1.07`).
8. Watch the tag's run (`gh run list -R JamesStratford/SoundMixir --workflow ci.yml --branch v1.07`).
   Done means **Fetch the UAT-tested candidate**, **CI passed** and **Deliver release** all
   `success`. If the public `release` environment has a required reviewer, the run waits for
   the user's approval on **Deliver release**; tell them.

A wrong tag already pushed cannot be fixed by moving it. If its run failed, nothing was
published: fix the cause and release the next version number. If it published, roll back
(below) and release the next version. A snapshot that reached public `dev` but was never
tagged is harmless: the next snapshot builds on it.

## Hotfix

Use when users need a fix and private `dev` holds work that must not ship yet.

```sh
git fetch origin && git fetch public
git switch -c hotfix/v1.06.1 published/v1.06
# commit the fix (or cherry-pick it from dev)
git push -u origin hotfix/v1.06.1        # builds and replaces the private uat prerelease
```

After the user has tested it and asked to release, with notes approved:

```sh
snapshot=$(git commit-tree "hotfix/v1.06.1^{tree}" -p "v1.06^{commit}" -m "SoundMixir 1.06.1")
git rev-list --count "v1.06^{commit}".."$snapshot"   # must print 1
git push public "$snapshot":refs/heads/hotfix/v1.06.1  # builds the public uat candidate
# watch it deliver, then:
git tag -a v1.06.1 "$snapshot" -m "- Fixed …"
python scripts/changelog.py check v1.06.1
git push public v1.06.1
git tag published/v1.06.1 hotfix/v1.06.1 && git push origin published/v1.06.1
```

Then open a private PR from `hotfix/v1.06.1` into `dev` so the fix is not lost (skip if it
was cherry-picked from `dev`). A hotfix build replaces the `uat` build in that repository;
tell the user, and push `dev` to private `test` again afterwards if they want testers back on
`dev`. Delete the private hotfix branch only after its PR merged. The public hotfix branch
never merges into public `dev`; ask the user before deleting it (its tag keeps the commit).

## Port a public pull request

Public PRs are never merged on `public`; the next snapshot would overwrite them. When the
user asks to take one:

```sh
git switch -c <feature-branch> origin/dev
gh pr view -R JamesStratford/SoundMixir <n> --json commits   # check the authors
curl -sL https://github.com/JamesStratford/SoundMixir/pull/<n>.patch | git am
```

`git am` keeps the contributor as author. Open the PR in the private repo as usual, and
note the contributor for the release's `Co-authored-by` lines. Comment on and close the
public PR only when the user asks, saying it ships in the next release.

## Rollback

Only when the user asks. Confirm the version to restore (the last good, published one) and
the version to withdraw. Releases live in the public repository:

```sh
gh workflow run rollback.yml -R JamesStratford/SoundMixir --ref dev -f restore=v1.06 -f withdraw=v1.07
gh run list -R JamesStratford/SoundMixir --workflow rollback.yml --limit 1 --json databaseId
gh run watch -R JamesStratford/SoundMixir <run-id> --exit-status
gh release list -R JamesStratford/SoundMixir --limit 5   # v1.06 Latest; v1.07 Pre-release
```

The run waits for approval if the `release` environment has a required reviewer; tell the
user. Then tell them to have users of the bad version download **Latest** again, and to
**Uninstall** the mic mixer from the bad version first if it installed it. A rollback is
not the fix: follow up with a hotfix or a new release from `dev`, which becomes Latest.

## Failures and what they mean

| Message or symptom | Cause | Action |
| --- | --- | --- |
| `test` run: **CI passed** or **Release x64** failed, nothing delivered | The commit's fmt, clippy, tests or release build failed | Testers keep their previous build; fix on private `dev` and push the fix to `test` (then publish a new snapshot) |
| Push to `test` rejected: not a fast-forward | `test` holds commits `dev` lacks | Do not force; report to the user |
| `test is at …, which is not on dev` | Something other than a `dev` commit was pushed | Push a `dev` commit; report how it happened |
| `rev-list --count` prints more than 1, or a push to `public` lists many objects | The commit is not a fresh snapshot of public `dev` | Stop: do not push. Remake it with `commit-tree -p public/dev` after `git fetch public` |
| Publish PR: public `dev` moved / conflict | Public `dev` changed since the snapshot was made | Close the PR, `git fetch public`, remake the snapshot |
| `has not finished its UAT delivery yet` | Tag pushed before the build delivered | Wait for **Deliver to UAT**, then **Re-run failed jobs** on the tag run |
| `was never built on test or hotfix/*` | Tagged a commit the public repo never built (e.g. the pre-merge snapshot SHA instead of public `dev`) | Push that commit to public `test`, wait for delivery, re-run the tag run |
| `No build of this commit passed` | Its build failed | Fix on private `dev`, publish the fix, release a new version |
| `lightweight tag` / `no release notes` | Tag made without `-a` or with an empty message | Nothing published, but the ruleset keeps the tag, so that version is used up; tell the user and tag the next version properly. `changelog.py check` before pushing prevents this |
| `Tag … now points at …` | Tag moved after the run started | Should be impossible with the ruleset; report it |
| `Release … already exists` | That version was already published | Nothing changed; if it is wrong, roll back and cut a new version |
| Artifact expired | Build older than 90 days | Publish a new snapshot, push it to public `test`, and release that |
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
GitHub side. Pipeline changes reach the public repository with the next snapshot.
