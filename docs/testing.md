# Testing

SoundMixir is tested in four layers. The first two run with `cargo test --workspace` on
any Windows machine, with no audio hardware and no administrator rights.

| Layer | Where | What it proves | Run with |
|---|---|---|---|
| Unit | `#[cfg(test)] mod tests` next to the code | One module's logic, in memory | `cargo test --workspace` |
| Integration | `crates/*/tests/*.rs` | Built pieces working across a real boundary: a process, a DLL export, a command line | `cargo test --workspace` |
| Device | `#[ignore = "needs audio devices"]` tests | Real WASAPI capture opens in the formats the effect asks for | `cargo test -p soundmixir -- --ignored` |
| End to end | By hand, see the README's *Getting started* | The installed effect mixing into a real microphone heard by another app | Install, Start, ON AIR, mic test |

## Unit tests

Keep them beside the code they test, in a `tests` module (or `module/tests.rs` when
large, as in `mic-apo/src/mic_mixer/tests.rs`). What makes a good one here:

- **Named for the behaviour**, as a sentence: `underrun_leaves_the_rest_untouched_and_rebuffers`,
  not `test_reader_2`. A failing name should tell you what broke.
- **Exact expectations.** Audio maths here is deterministic, so assert the whole
  output (`assert_eq!(samples, vec![0.75, 0.5, 0.25, 0.0])`) rather than its length or
  first element. Only use tolerances for genuinely inexact maths such as `log10`.
- **Real collaborators over mocks.** `mic_link::HeapLink` is the link in ordinary memory;
  use it instead of faking a reader or writer. Pure functions (`plan_install`,
  `root_processes_named`) take plain data, so tests need no Windows state.
- **Edges and failures, not just the happy path**: empty buffers, partial frames,
  wrap-around, a link recreated under the reader, corrupt settings files.
- **Contracts pinned.** `layout::shared_bytes_match_layout_version_1` fails if the bytes the
  app and the effect share move without `LAYOUT_VERSION` being bumped.
- **No sleeps, no clocks, no shared machine state.** Files go in a `tempfile::tempdir()`;
  shared sections use a `Local\` name made unique with the process id.

Some code can't be unit tested without Windows' audio engine (WASAPI streams, the
running effect in `audiodg.exe`, HKLM writes that need administrator rights). Keep that
code thin and move decisions into pure functions that can be tested, as `plan.rs` does
for the installer.

## Integration tests

Each file in a crate's `tests/` folder is built as its own program against the crate's
public API, so it can only use what other code can use. They exercise a seam the unit
tests can't reach:

| Test | Boundary it crosses |
|---|---|
| `crates/mic-link/tests/cross_process.rs` | Two processes and a real named shared section. The test re-runs its own executable as the app (`helper_writer_process`, a no-op unless `SOUNDMIXIR_TEST_WRITER_LINK` is set), streams numbered frames, and checks the effect side hears them in order, sees the mute and heartbeat, and is unmuted at the end |
| `crates/mic-apo/tests/dll_exports.rs` | The built `soundmixir_mic_apo.dll`, loaded with `LoadLibrary` and entered through `DllGetClassObject` / `DllCanUnloadNow` by name, as the audio engine does |
| `crates/mic-setup/tests/cli.rs` | The built `soundmixir-mic-setup.exe` run as a user would: exit codes, messages, `--report`. Only cases that fail before touching the registry |

To add one, create `crates/<crate>/tests/<name>.rs`, add any test-only crates under
`[dev-dependencies]`, and use `env!("CARGO_BIN_EXE_<bin>")` to run a binary from the same
package. Integration tests must leave the machine as they found it: never write HKLM or
open the `Global\` link the installed effect uses.

The app itself (`soundmixir`) is a binary crate, so it has no `tests/` folder: its
modules are tested by unit tests. If app-level integration tests are wanted later, move
the modules into a `src/lib.rs` and keep `main.rs` as a thin launcher.

## Device and end-to-end tests

The `#[ignore]`d device tests open real capture streams on the default audio devices
(silently). Run them on a machine with audio after changing `engine.rs`.

Installing the effect needs administrator rights and restarts Windows' audio service,
so it isn't automated. After changing `mic-apo`, `mic-setup` or the link, check by hand:
install on a test microphone, start a source, go on air, and listen in a mic test. Then
uninstall and confirm the device's effects are back as before.
