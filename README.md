# Windows Utils

A modern, lightweight, modular Windows 10/11 desktop utility hub built with **Rust**, **Tauri 2**, **React**, **TypeScript**, and **Tailwind CSS**.

Phase 4 adds GitHub Actions CI, signed GitHub Releases, and an in-app updater that reads `latest.json` from this repository.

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
  docs/
    ARCHITECTURE.md
    RELEASING.md
    TODO.md
  .github/workflows/
    ci.yml
    release.yml
```

Modules depend only on `module-api` and shared service traits. They never depend on each other. The host registers every module in `ModuleManager`, initializes them in isolation, and exposes the catalog to the UI over Tauri IPC.

Settings live in the OS app data directory (`%APPDATA%\WindowsUtils\settings.db` when the Tauri identifier is `WindowsUtils`) so application updates never overwrite user data.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for workspace boundaries, registration flow, and the Windows audio design.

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

## Phase 4 scope

Included:

- GitHub Actions CI with npm and Cargo caching
- Tagged release workflow for signed Windows installers and updater JSON
- Tauri updater, process relaunch, and Windows startup registration
- Dashboard, About, and Settings wired to real update status
- Fluent update banner with release notes, download progress, and Install & Restart
- Calm handling when the machine is offline or no release has been published yet

Scheduled later:

- Phase 5: installer polish, accessibility, diagnostics, and additional modules

See [docs/TODO.md](docs/TODO.md) for the phased checklist and remaining physical-device checks. Release steps are in [docs/RELEASING.md](docs/RELEASING.md).
