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

## Phase 3 — YouTube Player

- [x] Embed playback with the official YouTube IFrame Player API
- [x] Implement `ProcessAudioRouter` with `IAudioPolicyConfigFactory`
- [x] Route only the player process tree to the chosen device
- [x] Restore remembered output device and volume
- [x] Keep system-wide default playback unchanged
- [x] Fall back and notify the UI when the remembered device disconnects
- [x] Replace the Phase 1 mock router in the host
- [x] Fluent player UI with transport controls, seek bar, and output selector

## Phase 4 — Updates

- [x] Configure the Tauri updater against GitHub Releases
- [x] Check for updates on startup when the preference is enabled
- [x] Support stable and preview channels
- [x] Wire Dashboard and About update cards to real status
- [x] Sign release artifacts
- [x] GitHub Actions CI on `windows-latest` for fmt, clippy, tests, and frontend builds
- [x] GitHub Actions release workflow for signed NSIS/MSI installers and `latest.json`
- [x] In-app update banner with download progress and Install & Restart

## Phase 5 — Polish, reliability, and documentation

- [x] Launch at Windows startup
- [x] System tray icon, minimize to tray, start minimized
- [x] NSIS/MSI installer packaging and icons from Phase 4
- [x] Fluent consistency, focus rings, keyboard navigation, and empty/error/offline states
- [x] Dashboard favorites and recently used modules persisted in SQLite
- [x] Runtime unwrap/expect audit, structured shutdown, and frontend listener cleanup
- [x] README, architecture, releasing, and adding-a-module documentation
- [x] Audio Studio Milestone 1: capture engine, rolling Instant Replay buffer, Save Replay hotkey
- [x] Audio Studio Milestone 2: clip library, non-destructive editor, waveform preview, WAV/OGG export
- [x] Audio Studio Milestone 3: polyphonic soundboard, pages/buttons, hotkeys, and library integration
- [x] Audio Studio Milestone 4: real-time microphone + soundboard mixer, meters, limiter, and local monitoring
- [x] Audio Studio Milestone 5: virtual microphone via virtual audio cable
- [x] Audio Studio Milestone 6: clip speed/pitch/volume tools, compact soundboard, tray, settings, hardening, and 0.2.0 release
- [x] Audio Studio 0.2.1: compact window deadlock fix, editor transport, gain/volume/buffer range, and UI polish
- [x] Audio Studio 0.2.2: remove mixer and virtual microphone, add soundboard monitor output, fix repeated trims, and add zoom-to-fit
- [ ] Additional modules using the same registration path (see [ADDING_A_MODULE.md](ADDING_A_MODULE.md))
- [ ] Optional later: crash diagnostics UI and log export

## On-device verification for Tyler

These checks need a real Windows desktop with audio hardware. They are not covered by CI.

### Audio Switcher

- [ ] Unplug and replug a USB headset or DAC and confirm the UI, tray, and fallback path update without restarting
- [ ] Confirm the global shortcut toggles A/B while the window is hidden in the tray
- [ ] Confirm a conflicting shortcut shows a clear error and does not crash the app

### YouTube Player

- [ ] Bind the player to headphones while speakers remain the Windows default
- [ ] Confirm Audio Switcher default-device changes do not move the player
- [ ] Unplug the player device and confirm fallback playback plus the UI banner
- [ ] Restart the hub and confirm the remembered output and volume return

### Hub polish

- [ ] Toggle light and dark themes and confirm Dashboard, Audio Switcher, YouTube Player, Settings, About, and the update banner remain readable
- [ ] Star a module, open another module, restart the app, and confirm favorites and recently used survive
- [ ] Tab through navigation, Dashboard actions, Settings controls, and the update banner and confirm a visible focus ring
- [ ] Exit from the tray and confirm the process ends without leaving a stuck shortcut or tray icon
- [ ] Open the compact soundboard from the Soundboard tab and the tray, confirm it renders, stays always-on-top, closes independently, and reopens with the remembered size and position
- [ ] Confirm the main window stays interactive while the compact soundboard is open
- [ ] Play a soundboard clip to speakers and enable monitor output on headphones; confirm both hear the clip, monitor volume is independent, and matching devices do not double-play
- [ ] Unplug the monitor device and confirm primary playback continues, status updates, and the monitor reconnects when the device returns
- [ ] Trim a clip twice, trim after a cut, and trim with speed not equal to 1; confirm the waveform matches the heard audio and Reset edits restores the original
- [ ] Zoom into a clip, then use Zoom to fit or `0` and confirm the whole clip is visible again

## `v0.1.0` release checklist

Complete [RELEASING.md](RELEASING.md) in this order:

- [ ] Generate the Tauri updater keypair on a trusted machine
- [ ] Paste the public key into `src-tauri/tauri.conf.json` and commit that change
- [ ] Add `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` GitHub Actions secrets
- [ ] Confirm `package.json`, workspace `Cargo.toml`, and `tauri.conf.json` all read `0.1.0`
- [ ] Tag and push `v0.1.0`
- [ ] Confirm the GitHub Release contains NSIS, MSI, `.sig` files, and `latest.json`
- [ ] Install the build, open About, and confirm **Check for updates** no longer reports that signing is unconfigured
- [ ] Confirm `%APPDATA%\WindowsUtils\settings.db` still holds theme, devices, favorites, and update preferences after install
