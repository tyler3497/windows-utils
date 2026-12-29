# Windows Utils

A modern, lightweight, modular Windows 10/11 desktop utility hub built with **Rust**, **Tauri 2**, **React**, **TypeScript**, and **Tailwind CSS**.

The hub ships three isolated modules today: an audio output switcher, a YouTube player that can use a different playback device from the rest of Windows, and Audio Studio. Navigation, Dashboard cards, and Settings sections are built from the registered module catalog, so a new utility appears automatically once it is registered.

## Features

- Fluent-inspired shell with Dashboard, Settings, About, and per-module views
- Light, dark, and system themes persisted in SQLite
- Dashboard favorites, recently used modules, Audio Switcher quick controls, and update status
- Audio Switcher: enumerate playback devices, toggle Device A / Device B, global shortcut, tray menu, and fallback when a device disconnects
- YouTube Player: official IFrame playback with independent per-process output routing
- Audio Studio: Instant Replay, Clip Editor with speed/pitch/volume tools, soundboard with an optional compact window and second monitor output, and Audio Settings
- System tray, minimize-to-tray, start minimized, and launch at Windows startup
- Signed GitHub Releases updater with stable and preview channels
- Module isolation: a failed backend module or frontend view does not take down the rest of the hub

## Architecture

```
windows-utils/
  src/                      React + TypeScript frontend
  src-tauri/                Thin Tauri 2 host, tray, shortcut, updater, and IPC commands
  crates/
    core/                   Domain types, event bus, logging, SQLite settings
    module-api/             UtilityModule trait and ModuleManager
    audio-service/          AudioService trait, mock, and Windows Core Audio backend
    audio-switcher/         Module 1: audio device switcher
    youtube-service/        YouTube URL parsing + ProcessAudioRouter mock and Windows backend
    youtube-player/         Module 2: YouTube player with independent output routing
    audio-engine/           WASAPI capture and playback, rolling buffer, soundboard, format conversion
    audio-studio/           Module 3: Audio Studio Instant Replay, clip library, editor, and soundboard
  docs/
    ARCHITECTURE.md
    ADDING_A_MODULE.md
    RELEASING.md
    TODO.md
  .github/workflows/
    ci.yml
    release.yml
```

Modules depend only on `module-api` and shared service traits. They never depend on each other. The host registers every module in `ModuleManager`, initializes them in isolation, and exposes the catalog to the UI over Tauri IPC.

Settings live in the OS app data directory (`%APPDATA%\WindowsUtils\settings.db` when the Tauri identifier is `WindowsUtils`) so application updates never overwrite user data.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for workspace boundaries, registration flow, shutdown, and the Windows audio design. To add another utility, follow [docs/ADDING_A_MODULE.md](docs/ADDING_A_MODULE.md).

## Prerequisites

- Windows 10/11
- [Rust](https://rustup.rs/) stable MSVC toolchain (1.94 or newer)
- [Node.js](https://nodejs.org/) 20+
- Microsoft C++ Build Tools with the Desktop development with C++ workload
- Microsoft Edge WebView2 (already present on current Windows 10/11)

## Audio Studio

Audio Studio keeps Instant Replay, clip editing, and soundboard playback in one module. None of these paths change the Windows default playback or recording device.

- **Instant Replay** keeps a rolling 5 second to 5 minute buffer from system output, one application, or a microphone. Save Replay writes a WAV and registers the clip.
- **Clip Editor** stores a non-destructive recipe: trim, cut, split, fades, gain, speed, and pitch. Speed is 0.5×–2.0× with **Preserve pitch** (WSOLA time-stretch) or **Varispeed** (pitch follows speed). Pitch covers ±12 semitones plus cents without changing duration. Volume is a dB control from -60 to +1000 with a warning above +12 dB, plus peak normalize. Preview, Save, Save as new clip, WAV/OGG export, waveform duration, and soundboard buffers all use the rendered recipe. Original recordings stay untouched.
- **Soundboard** plays pre-decoded clips from pages and buttons, with hotkeys, overlap modes, and Stop All. An optional always-on-top compact window can be opened from the Soundboard tab or the tray. A second monitor output can play the same clips to headphones or another device, with its own toggle and volume.
- **Audio Settings** consolidates replay duration, capture source, hotkeys and conflicts, the storage folder, and the default export format.

Time-stretch and pitch-shift use an in-house WSOLA / cubic resampler (MIT). Rubber Band and other GPL stretchers are not used.

## Audio Studio capture notes

Instant Replay uses WASAPI. **System Output** records whatever is playing on a selected render device through shared-mode loopback. **Microphone** records a selected input endpoint. **Individual Application** uses Windows process loopback (`ActivateAudioInterfaceAsync`) on Windows 10 build 20348 and later. None of these modes change the Windows default playback or recording device.

A virtual audio cable is optional. Use one when you want to isolate an app onto a dedicated endpoint, capture a mix that is not the current default device, or work around a machine that has no usable loopback/render endpoint (some servers and VMs).

1. Install a virtual cable such as [VB-Audio Virtual Cable](https://vb-audio.com/Cable/).
2. Reboot if the installer asks, then confirm Windows Sound settings lists **CABLE Input** (playback) and **CABLE Output** (recording).
3. To capture one app without recording everything else, set that app's output device to **CABLE Input**.
4. In Audio Studio, choose **System Output** and select **CABLE Input**, or choose **Microphone** and select **CABLE Output**.
5. Start capture, then play audio through the cable. Save Replay writes a WAV under `%APPDATA%\WindowsUtils\audio\originals\`.

Leave the Windows default device unchanged if you still want other apps to play through speakers or headphones. Route only the source you want to record.

## Development

```powershell
npm install
npm run tauri dev
```

Frontend-only preview (browser, no native IPC):

```powershell
npm install
npm run dev
```

## Build and test

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

npm run typecheck
npm run build

cargo build -p windows-utils
npm run tauri build
```

`npm run tauri build` produces NSIS and MSI installers. Signed updater artifacts require the private key described in [docs/RELEASING.md](docs/RELEASING.md).

## Continuous integration and releases

Pushes to `main` and pull requests run `.github/workflows/ci.yml` on `windows-latest`.

Merging a version bump to `main`, pushing a semver tag such as `v0.1.0`, or running the **Release** workflow starts `.github/workflows/release.yml`. A `main` push creates `v<version>` when that tag is missing, then the workflow verifies that the tag matches the project version fields, builds signed NSIS and MSI installers, and publishes `latest.json` plus `.sig` files to GitHub Releases. If the tag already exists, the `main` push skips the release.

The first signed release also needs a generated updater keypair. Until that public key replaces `REPLACE_WITH_TAURI_SIGNING_PUBLIC_KEY` in `src-tauri/tauri.conf.json`, the app compiles and **Check for updates** reports that signing setup is still pending.

## Documentation

| Document | Purpose |
| --- | --- |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Workspace layout, module isolation, audio routing, updater, IPC |
| [docs/ADDING_A_MODULE.md](docs/ADDING_A_MODULE.md) | Add a Rust + React module so it appears in navigation, Dashboard, and Settings |
| [docs/RELEASING.md](docs/RELEASING.md) | Signing keys, `v0.1.0` tag, and in-app update verification |
| [docs/TODO.md](docs/TODO.md) | Phased checklist and remaining on-device checks |

See [docs/TODO.md](docs/TODO.md) for the remaining physical-device checks and the `v0.1.0` release checklist. Release steps are in [docs/RELEASING.md](docs/RELEASING.md).
