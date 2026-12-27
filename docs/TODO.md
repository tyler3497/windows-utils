# TODO

Phased checklist for the Personal Windows Utility Hub.

## Phase 1 — Foundation

- [x] Rust workspace with `src-tauri` and feature crates
- [x] Tauri 2 application shell and window setup
- [x] `UtilityModule` trait and isolated `ModuleManager` registration
- [x] Typed event bus, structured logging, shared error types
- [x] SQLite settings database in the OS app data directory
- [x] Versioned schema migrations
- [x] Centralized settings: theme, startup, tray, updates, per-module JSON
- [x] `AudioService` trait + mock implementation
- [x] Audio Switcher module registered with settings schema
- [x] `ProcessAudioRouter` trait, YouTube URL parsing, mock router
- [x] YouTube Player module registered with settings schema
- [x] React + TypeScript + Vite + Tailwind Fluent-inspired UI
- [x] Dynamic module navigation, dashboard cards, and settings tabs
- [x] Dashboard, Settings, About, and isolated module views
- [x] Light / dark / system theme persisted through IPC
- [x] Unit tests for migrations, settings, module isolation, and URL parsing

## Phase 2 — Audio Switcher

- [x] Implement Windows `AudioService` with `IMMDeviceEnumerator`
- [x] Subscribe to device changes with `IMMNotificationClient`
- [x] Switch the default playback device through `IPolicyConfig`
- [x] Enumerate real devices in the Audio Switcher UI
- [x] Persist Device A, Device B, and fallback selections
- [x] Register and handle the global shortcut
- [x] Fall back when a preferred device disappears
- [x] Replace the Phase 1 mock audio backend in the host
- [x] System tray menu for switch / Device A / Device B / open / exit
- [x] Minimize to tray and start minimized window lifetime handling

Manual checks that still need physical hardware:

- Unplug and replug a USB headset or DAC and confirm the UI, tray, and fallback path update without restarting
- Confirm the global shortcut toggles A/B while the window is hidden in the tray
- Confirm a conflicting shortcut shows a clear error and does not crash the app

## Phase 3 — YouTube Player

- [x] Embed playback with the official YouTube IFrame Player API
- [x] Implement `ProcessAudioRouter` with `IAudioPolicyConfigFactory`
- [x] Route only the player process tree to the chosen device
- [x] Restore remembered output device and volume
- [x] Keep system-wide default playback unchanged
- [x] Fall back and notify the UI when the remembered device disconnects
- [x] Replace the Phase 1 mock router in the host
- [x] Fluent player UI with transport controls, seek bar, and output selector

Manual checks that still need two physical outputs:

- Bind the player to headphones while speakers remain the Windows default
- Confirm Audio Switcher default-device changes do not move the player
- Unplug the player device and confirm fallback playback plus the UI banner
- Restart the hub and confirm the remembered output and volume return

## Phase 4 — Updates

- [x] Configure the Tauri updater against GitHub Releases
- [x] Check for updates on startup when the preference is enabled
- [x] Support stable and preview channels
- [x] Wire Dashboard and About update cards to real status
- [x] Sign release artifacts
- [x] GitHub Actions CI on `windows-latest` for fmt, clippy, tests, and frontend builds
- [x] GitHub Actions release workflow for signed NSIS/MSI installers and `latest.json`
- [x] In-app update banner with download progress and Install & Restart

Before the first signed release, Tyler still needs to generate the updater keypair and add the GitHub secrets. Follow [RELEASING.md](RELEASING.md).

## Phase 5 — Desktop integration and polish

- [x] Launch at Windows startup
- [x] System tray icon, minimize to tray, start minimized
- [ ] Installer packaging and icons
- [ ] Accessibility and keyboard navigation pass
- [ ] Crash diagnostics and log export
- [ ] Additional modules using the same registration path
