# Agent notes

## Promotion and releases

Feature PRs merge into `dev`; nothing there is delivered. Follow the
`promote-and-release` skill (`.claude/skills/promote-and-release/SKILL.md`) for anything
past that; [docs/ci-cd.md](docs/ci-cd.md) is the pipeline reference.

- Push a `dev` commit to `test` (UAT build for testers) or push a `hotfix/*` branch only
  when the user asks: each build spends billed Windows minutes and replaces what testers run.
- Push a `v*` release tag only when the user explicitly asks to release, after they have
  approved the notes: it publishes a release and makes it Latest.
- Run the Rollback workflow only when the user explicitly asks to roll back.
- There are no promotion PRs and no `uat` or `release` branches. Never force-push `test`,
  and never move or delete a `v*` tag.

## Before merging into `dev`

PRs into `dev` run no CI (it bills Windows minutes) and `dev` requires no status check, so
nothing stops a broken merge but you. Run these locally on the PR's branch, all passing,
before merging, and say in the PR that you did:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python -m unittest discover -s tests -p 'test_*.py'
```

Don't wait for checks on a PR into `dev`: none will come. To have CI check a branch
anyway, run the CI workflow on it (`gh workflow run ci.yml --ref <branch>`).

## Third-party notices

`THIRD_PARTY_NOTICES.txt` ships in the release zip and must match `Cargo.lock`. After
adding, removing or updating a dependency, regenerate it (install once with
`cargo install cargo-about --locked --features cli`):

```sh
cargo about generate --workspace --fail -c legal/about.toml legal/notices.hbs -o THIRD_PARTY_NOTICES.txt
```

`tests/test_notices.py` fails CI when it is stale. If `--fail` rejects a new crate's licence,
don't add the licence to `legal/about.toml` without asking the user. SoundMixir is
GPL-3.0-or-later, so a new licence must be GPLv3-compatible: GPL-2.0-only, for example, is
not, and any copyleft dependency limits a future closed-source edition.
