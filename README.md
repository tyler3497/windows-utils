# Windows Utils

A modern, lightweight, modular Windows 10/11 desktop utility hub built with **Rust**, **Tauri 2**, **React**, **TypeScript**, and **Tailwind CSS**.

Phase 2 adds real Windows playback-device switching: Core Audio enumeration, `IPolicyConfig` default-device changes, event-driven refresh, a global shortcut, and a system tray menu.

## Architecture

```
windows-utils/
  src/                      React + TypeScript frontend
  src-tauri/                Thin Tauri 2 host, tray, shortcut, and IPC commands
  crates/
    core/                   Domain types, event bus, logging, SQLite settings
    module-api/             UtilityModule trait and ModuleManager
    audio-service/          AudioService trait, mock, and Windows Core Audio backend
    audio-switcher/         Module 1: audio device switcher
    youtube-service/        YouTube URL parsing + ProcessAudioRouter mock
    youtube-player/         Module 2: YouTube player
  docs/
    ARCHITECTURE.md
    TODO.md
```

Modules depend only on `module-api` and shared service traits. They never depend on each other. The host registers every module in `ModuleManager`, initializes them in isolation, and exposes the catalog to the UI over Tauri IPC.

Settings live in the OS app data directory (`%APPDATA%\WindowsUtils\settings.db` when the Tauri identifier is `WindowsUtils`) so application updates never overwrite user data.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for workspace boundaries, registration flow, and the Windows audio design.

## Prerequisites

- Windows 10/11
- [Rust](https://rustup.rs/) stable MSVC toolchain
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
cargo clippy --workspace --all-targets
cargo test --workspace

npm run typecheck
npm run build

npm run tauri build
```

## Phase 2 scope

Included:

- Windows Core Audio enumeration and default-device detection
- Default playback switching through `IPolicyConfig`
- Event-driven device monitoring with `IMMNotificationClient`
- Device A / Device B toggle, fallback, and manual selection
- Persistent audio switcher settings and a live global shortcut
- System tray actions plus minimize-to-tray / start-minimized behavior
- Fluent Audio Switcher UI and Dashboard quick switch

Scheduled later:

- Phase 3: YouTube playback with independent process audio routing
- Phase 4: GitHub Releases updater
- Phase 5: startup registration, packaging, and polish

See [docs/TODO.md](docs/TODO.md) for the phased checklist and remaining physical-device checks.
