# Architecture

Windows Utils is a modular desktop hub. The Tauri host owns the window, IPC, tray, global shortcut, and process lifetime. Feature work lives in Rust crates that register through a shared module API. The React frontend builds navigation, dashboard cards, and settings tabs from the registered module catalog.

## Workspace boundaries

| Crate / package | Responsibility |
| --- | --- |
| `src-tauri` | Tauri 2 entry, window/tray lifetime, shortcut registration, IPC commands |
| `crates/core` | Domain types, errors, typed event bus, `tracing` setup, SQLite migrations and settings |
| `crates/module-api` | `UtilityModule` trait, module context, settings schema, `ModuleManager` |
| `crates/audio-service` | `AudioService` trait, mock implementation, Windows Core Audio backend |
| `crates/audio-switcher` | Module 1, depends on `module-api` + `audio-service` |
| `crates/youtube-service` | YouTube URL parsing, `ProcessAudioRouter` trait and mock |
| `crates/youtube-player` | Module 2, depends on `module-api` + `youtube-service` |
| `src/` | React UI, frontend `ModuleRegistry`, Fluent-inspired shell |

Rules:

- Modules depend only on `module-api` and shared service traits.
- Modules never depend on each other.
- `core` has no Tauri or UI dependency.
- The host is the only crate that knows the full module list.

## Module registration flow

1. The Tauri `setup` hook resolves the app data directory and opens `settings.db`.
2. The host constructs shared services. Phase 2 injects the Windows Core Audio `AudioService` and the mock `ProcessAudioRouter`.
3. The host registers `AudioSwitcherModule` and `YoutubePlayerModule` with `ModuleManager`.
4. `ModuleManager::init_all` initializes each module inside `catch_unwind`. A failed or panicking module is recorded and the remaining modules still start.
5. The frontend calls `get_module_catalog` on startup and builds:
   - left-rail module items
   - dashboard cards
   - per-module Settings sections from each module's schema
6. Frontend views are looked up in `ModuleRegistry` by module id and wrapped in a React `ErrorBoundary`.

```
UI  --IPC-->  src-tauri commands  -->  ModuleManager / Database / AudioSwitcherController
                                      |
                                      +--> audio-switcher --> AudioService
                                      +--> youtube-player --> ProcessAudioRouter
```

## Settings persistence

`crates/core` stores:

- App settings: theme (`light` \| `dark` \| `system`), launch at startup, minimize to tray, start minimized, update preferences
- Per-module settings: generic JSON key-value rows namespaced by module id

The database path is `app_data_dir()/settings.db`. With identifier `WindowsUtils`, Tauri resolves this to `%APPDATA%\WindowsUtils\settings.db` on Windows. Schema changes go through versioned migrations recorded in `schema_migrations`.

Audio switcher settings (`deviceA`, `deviceB`, `fallbackDevice`, `globalShortcut`, `shortcutEnabled`) live in the `audio-switcher` module namespace.

## Event bus and logging

`EventBus` is a cloneable `tokio::sync::broadcast` channel of typed `HubEvent` values (`SettingsChanged`, `ThemeChanged`, module lifecycle events, and audio device/switcher changes). Logging uses `tracing` + `tracing-subscriber` and honors `RUST_LOG`.

## Windows Core Audio design (Phase 2)

The Windows `AudioService` talks to Core Audio:

- `IMMDeviceEnumerator` lists active render endpoints (`EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)`) and reads friendly names from `IPropertyStore` / `PKEY_Device_FriendlyName`
- `GetDefaultAudioEndpoint(eRender, eConsole)` identifies the current default playback device
- `IMMNotificationClient` runs on a dedicated COM thread and forwards add/remove/state/default/property changes
- Undocumented `IPolicyConfig::SetDefaultEndpoint` switches the console, multimedia, and communications roles

Switching is isolated in `crates/audio-service/src/windows_backend/policy_config.rs`. The implementation does not use `IAudioEndpointVolume` and does not shell out to PowerShell or other executables.

The audio switcher keeps Device A, Device B, a fallback device, and a global shortcut. Toggle behavior:

1. If Device A is the current default, switch to Device B
2. If Device B is the current default, switch to Device A
3. Otherwise switch to the configured fallback device

If a preferred device disappears, the controller attempts the fallback when it is available and otherwise reports a clear error. The UI and tray refresh from `audio-switcher://changed` events instead of polling.

## Planned YouTube independent routing design (Phase 3)

YouTube playback must not change the system-wide default device.

- Parse and validate the URL with `youtube-service`
- Host playback in an isolated WebView2 process so the player has its own audio session
- Route that process tree with `IAudioPolicyConfigFactory` (the per-application output API used by Windows "App volume and device preferences")
- Persist the remembered output device and volume in the module settings namespace

Phase 1 only validates URLs and stores those settings.

## Planned GitHub Releases updater (Phase 4)

The About and Dashboard views already reserve an update area. Phase 4 will:

- Publish signed Windows artifacts to GitHub Releases
- Check the configured channel (`stable` or `preview`) on startup when enabled
- Download and apply updates through the Tauri updater plugin
- Keep user settings in app data so upgrades never replace `settings.db`

## IPC surface

| Command | Purpose |
| --- | --- |
| `get_module_catalog` | Registered modules plus settings schemas |
| `list_modules` | Registered module list |
| `get_settings` / `update_settings` | Centralized app settings |
| `get_theme` / `set_theme` | Theme preference |
| `get_module_settings` / `set_module_settings` | Per-module JSON settings |
| `health` / `diagnostics` | Hub status for Dashboard and About |
| `validate_youtube_url` | Phase 1 URL validation without playback |
| `list_audio_devices` | Active playback devices |
| `get_audio_switcher_state` | Current output, A/B/fallback slots, shortcut status |
| `toggle_audio_output` | Device A / Device B / fallback toggle |
| `select_audio_device` | Manual selection of any active playback device |
