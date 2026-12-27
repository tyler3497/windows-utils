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

- [ ] Implement Windows `AudioService` with `IMMDeviceEnumerator`
- [ ] Subscribe to device changes with `IMMNotificationClient`
- [ ] Switch the default playback device through `IPolicyConfig`
- [ ] Enumerate real devices in the Audio Switcher UI
- [ ] Persist Device A, Device B, and fallback selections
- [ ] Register and handle the global shortcut
- [ ] Fall back when a preferred device disappears
- [ ] Replace the Phase 1 mock audio backend in the host

## Phase 3 — YouTube Player

- [ ] Embed playback in an isolated WebView2 process
- [ ] Implement `ProcessAudioRouter` with `IAudioPolicyConfigFactory`
- [ ] Route only the player process tree to the chosen device
- [ ] Restore remembered output device and volume
- [ ] Keep system-wide default playback unchanged
- [ ] Replace the Phase 1 mock router in the host

## Phase 4 — Updates

- [ ] Configure the Tauri updater against GitHub Releases
- [ ] Check for updates on startup when the preference is enabled
- [ ] Support stable and preview channels
- [ ] Wire Dashboard and About update cards to real status
- [ ] Sign release artifacts

## Phase 5 — Desktop integration and polish

- [ ] Launch at Windows startup
- [ ] System tray icon, minimize to tray, start minimized
- [ ] Installer packaging and icons
- [ ] Accessibility and keyboard navigation pass
- [ ] Crash diagnostics and log export
- [ ] Additional modules using the same registration path
