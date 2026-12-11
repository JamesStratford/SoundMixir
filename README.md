<p align="center">
  <img src="assets/brand/banner.png" alt="SoundMixir: play any app through your microphone" width="100%">
</p>

# SoundMixir

SoundMixir plays audio from any running app through your microphone on Windows. Pick a
browser tab, Spotify or a game. People on Discord, Zoom, Steam or in-game voice chat
hear it mixed with your voice, and you don't change the microphone setting in any of
those apps.

You don't need sound files or a virtual audio cable. SoundMixir mixes into the
microphone you already use.

## Compared with the usual options

There are usually two ways to play audio into a voice chat. A soundboard plays sound
files you've saved in advance. A virtual audio cable adds a fake microphone that you
select in every app. SoundMixir does neither.

| | Sound-file soundboard | Virtual audio cable | SoundMixir |
|---|:---:|:---:|:---:|
| Plays live audio from any app | No | Yes | Yes |
| Works without saved sound files | No | Yes | Yes |
| Your real mic stays selected in every app | Yes | No | Yes |
| No extra audio device to install | Yes | No | Yes |
| Your voice is never delayed | Yes | Depends on setup | Yes |

## Features

- **Any running app as a source.** SoundMixir captures an app and its child processes,
  so `chrome.exe` covers every tab. The source picker shows each app's icon and name and
  has a search box.
- **On-air control.** There's an ON AIR button, plus global hotkeys that work while the
  window is minimised, including hold-to-play. Minimising or closing the window sends it
  to the tray, and clicking the tray icon brings it back.
- **Mute your voice only.** You can mute your own mic and keep the app playing.
- **Visualiser.** It shows the last 4 seconds of the source, so you can confirm it's
  being captured before you go on air.
- **Clean audio.** Audio is 32-bit float throughout. Volume and on-air changes ramp
  across a buffer, so they don't click, and a soft clipper acts only on peaks above
  −0.9 dBFS.
- **Exact uninstall.** The installer records every setting before changing it, and
  uninstalling restores those settings.
- **Light and dark themes.** It follows the Windows theme by default.

## Requirements

- Windows 10 version 2004 or later, or Windows 11, 64-bit. Per-app capture needs 2004 or
  later.
- Administrator rights once, to install the mic mixer.

## Getting started

1. Build SoundMixir (see [Building](#building)) and run `SoundMixir.exe`.
2. Under **Mic**, check the selected microphone. The mic that Windows calls *Default
   Device* is selected to begin with, because that's the one apps such as Discord and
   games record from when they're set to "Default".
3. Click **Install…** and accept the administrator prompt. Windows audio drops out for a
   few seconds while the audio service restarts.
4. Under **Source**, pick the app to stream, for example `chrome.exe`. Capture starts
   immediately, and the visualiser moves when the app plays sound. If the app isn't
   running yet, SoundMixir waits for it.
5. Click **ON AIR** or press `Ctrl+Shift+F9`. To test, use the Steam mic test or a site
   such as mictests.com.

The status line under the mic shows what's happening:

| Status | Meaning |
|---|---|
| Mic mixer not installed | Click **Install…** |
| Ready: waiting for an app to use the mic | Installed. Nothing is recording the mic, or the source app isn't running |
| Mixing into the mic | Working: an app is recording and SoundMixir is feeding it |
| Checking… | SoundMixir is recording from the mic for a moment to check that Windows loaded the mixer |
| Not working | Windows didn't load the mixer on this mic. The callout says what to try, and **Save report** collects the details |

After installing, SoundMixir checks the mixer by itself. Click **Test** to check again at
any time.

### Hotkeys

Hotkeys work while SoundMixir is in the background, and you can change them in the
window.

| Action | Default |
|---|---|
| Toggle source on air | `Ctrl+Shift+F9` |
| Hold to play source | `Ctrl+Shift+F10` |
| Mute / unmute your voice | `Ctrl+Shift+F11` |

Settings are saved to `%APPDATA%\SoundMixir\config\settings.json`.

## How it works

![How SoundMixir works](docs/architecture.png)

<sub>Diagram source: [`docs/architecture.excalidraw`](docs/architecture.excalidraw). Open
it at [excalidraw.com](https://excalidraw.com) to edit it.</sub>

SoundMixir has three parts. The app and the mic mixer run in separate processes and
exchange audio through shared memory.

1. **The app (`SoundMixir.exe`)** captures one application and its child processes with
   Windows' per-app loopback API. It captures in the microphone's own format, applies
   volume and on-air switching, and writes the result to a lock-free ring buffer in
   shared memory.
2. **The mic mixer (`soundmixir_mic_apo.dll`)** is an *audio processing object* (APO),
   an effect that the Windows audio engine (`audiodg.exe`) runs on the microphone. Every
   10 ms buffer the mic records passes through it, after any effects from the mic's
   vendor. The mixer adds SoundMixir's audio and passes the buffer on, so your voice is
   never delayed.
3. **The installer (`soundmixir-mic-setup.exe`)** installs the mixer on your microphone
   once, with administrator permission, and removes it exactly.

Soundpad's developer has described the same approach for Soundpad: a component on the
recording device, not hooks inside other apps.

### What installing changes

Before it changes anything, `soundmixir-mic-setup` saves every value it's about to
change to `%ProgramData%\SoundMixir\mic-install.json`. **Uninstall** can then restore
the microphone exactly, even after a failed install. Installing:

- copies the mixer to `%ProgramFiles%\SoundMixir\`;
- registers it as a COM class and an audio processing object;
- adds it to the microphone's endpoint effect list
  (`PKEY_CompositeFX_EndpointEffectClsid`), *after* any vendor effects. If a vendor
  effect is in the older single-effect entry, the installer moves it into the list so
  both effects run;
- turns on the mic's "audio enhancements" if they're off;
- sets `DisableProtectedAudioDG`, because development builds aren't signed by Microsoft.

> [!WARNING]
> While the mixer is installed, Windows' protected-audio path is off. Some DRM-protected
> video (for example Netflix in Edge) may play without sound. Uninstalling restores it.
> A Microsoft-signed release build wouldn't need this.

To preview an install without changing anything:

```sh
soundmixir-mic-setup install --endpoint "<capture device id>" --dry-run
soundmixir-mic-setup status  --endpoint "<capture device id>"
```

## Troubleshooting

- **The visualiser doesn't move.** SoundMixir isn't capturing the source. Check that the
  app is playing, and press ⟳ to refresh the app list if the app was restarted.
- **The visualiser moves, but nobody hears it.** Check the status line. If it never
  reaches *Mixing into the mic* while something is recording, read the mixer's log at
  `%ProgramData%\SoundMixir\logs\effect.log`. The log records each step Windows takes with
  the effect, and the reason for any refusal.
- **One app hears it and another doesn't.** Apps that record in *raw* mode, or take
  exclusive control of the mic, bypass all audio effects. Soundpad has the same
  limitation.
- **It works on one PC but not another.** Click **Test** under the mic. If it says
  *Not working*, click **Save report** (or **Settings → Save diagnostic report**) and send
  the file it shows. The report lists the audio devices, the mixer's install state on the
  chosen mic, and the end of both logs. It holds device names and Windows settings, not
  audio.
- **Discord, a game or Steam doesn't hear it.** Check which mic the app records from.
  If it's set to "Default", it uses the mic marked *Default Device* in Windows sound
  settings, and SoundMixir warns when that isn't the mic with the mixer. Pick the same mic
  in both places. In Discord, also try turning off *Noise suppression* and *Echo
  cancellation*, which can remove music.
- **The mic is in use by another app.** An app with *exclusive mode* on can stop the
  check and other apps from recording. Close it, or turn off *Allow applications to take
  exclusive control* in the mic's properties.
- **Windows blocks access to the mic.** Turn on *Let desktop apps access your
  microphone* in Windows privacy settings.
- **Logs.** The app writes to `%LOCALAPPDATA%\SoundMixir\logs\soundmixir.log`, and the
  mixer writes to `%ProgramData%\SoundMixir\logs\effect.log`.
  `soundmixir-mic-setup.exe diagnose` prints the same install details as the report,
  without administrator rights.
- **It stopped working after a driver update.** Reinstalling a mic's driver or vendor
  software (for example G HUB) can rewrite its effect settings. The status shows *not
  installed*. Click **Install…** again.

## Known limitations

- The mixer is installed on one microphone at a time. Choosing another mic and clicking
  **Install…** moves it.
- It has been verified on a Logitech PRO X wireless headset. Other mics should work.
  Mics with no existing effects, Bluetooth headsets and virtual mics haven't been tested.
- When an app runs several separate process trees, only the first is captured.

## Building

Building needs Rust 1.88 or later (edition 2024) on Windows.

```sh
cargo build --workspace --release        # app, setup tool and mixer DLL, side by side
cargo test --workspace                   # no audio hardware or admin rights needed
cargo test -p soundmixir -- --ignored    # also opens real audio devices (silently)
```

The app expects `soundmixir-mic-setup.exe` and `soundmixir_mic_apo.dll` next to
`SoundMixir.exe`, which is where a workspace build puts them.
[docs/testing.md](docs/testing.md) describes the unit, integration, device and
end-to-end tests.

### Project layout

| Path | What it does |
|---|---|
| `src/app.rs` | The egui window |
| `src/audio/engine.rs` | Captures the source and streams it into the mic link |
| `src/audio/scope.rs` | Data behind the visualiser |
| `src/audio/sources.rs` | Source types and process lookup |
| `src/audio/devices.rs` | Audio device enumeration |
| `src/audio/controls.rs` | Lock-free state shared by GUI, hotkeys and audio |
| `src/hotkeys.rs` | Global hotkeys |
| `src/tray.rs` | The tray icon and its menu |
| `src/settings.rs` | Saved settings |
| `crates/mic-link` | The shared-memory ring between app and mixer, plus the gain ramp and soft clip |
| `crates/mic-apo` | The mic mixer DLL: a COM audio processing object, aggregatable as audiodg requires |
| `crates/mic-setup` | Install, uninstall and status for the mixer, and the elevation prompt |
| `assets/brand` | Logo, app icon, README banner and the script that generates them ([brand kit](docs/brand.md)) |
| `legal` | Config and template that generate `THIRD_PARTY_NOTICES.txt` |

### Keeping the diagram current

The diagram shows real values from the code, so it's tested like code.

- `cargo test -p soundmixir diagram_facts` reads the link name, the ring size, every link
  header field, the mixer's class ID, the registry keys setup writes and the default
  hotkeys from the source. It fails if `docs/architecture.excalidraw` no longer shows
  them.
- Git hooks in `.githooks/` check commits. Enable them once per clone:

  ```sh
  git config core.hooksPath .githooks
  ```

  - `pre-commit` runs that test when code the diagram describes is staged. It also
    rejects a changed `.excalidraw` without its re-rendered `.png`.
  - `commit-msg` rejects a commit that changes that code without touching the diagram,
    unless the message says why the diagram is still correct:

    ```text
    Diagram-Reviewed: renamed a private helper, no change to the flow
    ```

- A Claude Code hook in `.claude/settings.json` reminds Claude, after it edits one of
  those files, to update the diagram or add the trailer.

The files the diagram describes are listed in
[`docs/diagram-watch.txt`](docs/diagram-watch.txt). Add to it as the architecture grows.
To edit the diagram, open the `.excalidraw` file at
[excalidraw.com](https://excalidraw.com) and export it over `docs/architecture.png`.

### Branches and releases

Development is trunk-based. Feature PRs merge into `dev` after fmt, clippy and the tests
pass locally. PRs into `dev` don't run CI, to save billed Windows minutes.
Fast-forwarding `test` to a `dev` commit builds it once and publishes it as the `uat`
prerelease for testers. An annotated `v*` tag on that commit publishes the same build as
a release. Hotfixes are `hotfix/*` branches cut from a release tag. A bad release is
rolled back by pinning an earlier one, never by moving a tag.

```text
feature branch ──PR──► dev ──push──► test ──► uat prerelease ──v* tag──► release
```

[docs/ci-cd.md](docs/ci-cd.md) covers sending `dev` to testers, releasing, hotfixes and
rollback. Download the newest release from the repository's **Releases** page
(**Latest**).

## Licence

Copyright © 2026 James Stratford.

SoundMixir is free software: you can redistribute it and/or modify it under the terms of
the GNU General Public License as published by the Free Software Foundation, either
version 3 of the License, or (at your option) any later version. It is distributed in the
hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See [LICENSE.txt](LICENSE.txt) for the
full licence.

The open-source crates it bundles, and their licences, are listed in
[THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt). Both files ship in the release zip.

You are responsible for the audio you play through SoundMixir. Don't rebroadcast material
you have no right to share, get around copy protection, or relay other people's
conversations without their consent.
