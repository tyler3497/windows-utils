# Windows Utils

A modern, lightweight, modular Windows 10/11 desktop utility hub built with **Rust**, **Tauri 2**, **React**, **TypeScript**, and **Tailwind CSS**.

The hub ships isolated modules for audio output switching, YouTube playback on a dedicated device, and an experimental Discord Input Profile feasibility probe. Navigation, Dashboard cards, and Settings sections are built from the registered module catalog, so a new utility appears automatically once it is registered.

## Features

- Fluent-inspired shell with Dashboard, Settings, About, and per-module views
- Light, dark, and system themes persisted in SQLite
- Dashboard favorites, recently used modules, Audio Switcher quick controls, and update status
- Audio Switcher: enumerate playback devices, toggle Device A / Device B, global shortcut, tray menu, and fallback when a device disconnects
- YouTube Player: official IFrame playback with independent per-process output routing
- Discord Voice Profiles (Experimental): Stage 1 detection, RegisterHotKey shortcuts, UI Automation inspection, RPC probe, and focus-preservation diagnostics. Input Profile switching stays disabled until a safe method is verified.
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
    discord-profiles-service/ Discord detection, UIA inspection, RPC probe, hotkeys
    discord-profiles/       Module 3: experimental Discord Input Profile feasibility
  docs/
    ARCHITECTURE.md
    ADDING_A_MODULE.md
    DISCORD_INPUT_PROFILES.md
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

Pushing a semver tag such as `v0.1.0` runs `.github/workflows/release.yml`, which verifies that the tag matches the project version fields, builds signed NSIS and MSI installers, and publishes `latest.json` plus `.sig` files to GitHub Releases.

The first signed release also needs a generated updater keypair. Until that public key replaces `REPLACE_WITH_TAURI_SIGNING_PUBLIC_KEY` in `src-tauri/tauri.conf.json`, the app compiles and **Check for updates** reports that signing setup is still pending.

## Documentation

| Document | Purpose |
| --- | --- |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Workspace layout, module isolation, audio routing, updater, IPC |
| [docs/ADDING_A_MODULE.md](docs/ADDING_A_MODULE.md) | Add a Rust + React module so it appears in navigation, Dashboard, and Settings |
| [docs/DISCORD_INPUT_PROFILES.md](docs/DISCORD_INPUT_PROFILES.md) | Stage 1 Discord Input Profile feasibility findings and safety rules |
| [docs/RELEASING.md](docs/RELEASING.md) | Signing keys, `v0.1.0` tag, and in-app update verification |
| [docs/TODO.md](docs/TODO.md) | Phased checklist and remaining on-device checks |

See [docs/TODO.md](docs/TODO.md) for the remaining physical-device checks and the `v0.1.0` release checklist. Release steps are in [docs/RELEASING.md](docs/RELEASING.md).
