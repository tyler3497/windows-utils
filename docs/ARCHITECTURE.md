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
| `crates/youtube-service` | YouTube URL parsing, `ProcessAudioRouter` trait, mock, and Windows `IAudioPolicyConfigFactory` backend |
| `crates/youtube-player` | Module 2, depends on `module-api` + `youtube-service` + `audio-service` |
| `crates/audio-engine` | WASAPI capture and preview playback, device/session enumeration, rolling replay buffer, mixer, and virtual microphone render |
| `crates/audio-studio` | Module 3, depends on `module-api` + `audio-engine` |
| `src/` | React UI, frontend `ModuleRegistry`, Fluent-inspired shell |

Rules:

- Modules depend only on `module-api` and shared service traits.
- Modules never depend on each other.
- `core` has no Tauri or UI dependency.
- The host is the only crate that knows the full module list.

## Module registration flow

1. The Tauri `setup` hook resolves the app data directory and opens `settings.db`.
2. The host constructs shared services. Phase 2 injects the Windows Core Audio `AudioService`. Phase 3 injects the Windows `ProcessAudioRouter`.
3. The host registers `AudioSwitcherModule`, `YoutubePlayerModule`, and `AudioStudioModule` with `ModuleManager`.
4. `ModuleManager::init_all` initializes each module inside `catch_unwind`. A failed or panicking module is recorded and the remaining modules still start.
5. The frontend calls `get_module_catalog` on startup and builds:
   - left-rail module items
   - dashboard cards, favorites, and recently used modules
   - per-module Settings sections from each module's schema
6. Frontend views are looked up in `ModuleRegistry` by module id and wrapped in a React `ErrorBoundary`. Dashboard, Settings, and About are isolated the same way so a view crash cannot take down the shell.

```
UI  --IPC-->  src-tauri commands  -->  ModuleManager / Database / AudioSwitcherController / YoutubePlayerController
                                      |
                                      +--> audio-switcher --> AudioService
                                      +--> youtube-player --> AudioService + ProcessAudioRouter
                                      +--> audio-studio --> audio-engine (capture, soundboard, mixer)
```

## Settings persistence

`crates/core` stores:

- App settings: theme (`light` \| `dark` \| `system`), launch at startup, minimize to tray, start minimized, update preferences, favorite module ids, and recently opened module ids
- Per-module settings: generic JSON key-value rows namespaced by module id

The database path is `app_data_dir()/settings.db`. With identifier `WindowsUtils`, Tauri resolves this to `%APPDATA%\WindowsUtils\settings.db` on Windows. Schema changes go through versioned migrations recorded in `schema_migrations`.

Audio switcher settings (`deviceA`, `deviceB`, `fallbackDevice`, `globalShortcut`, `shortcutEnabled`) live in the `audio-switcher` module namespace.

YouTube player settings (`rememberedOutputDevice`, `volume`) live in the `youtube-player` module namespace.

Audio Studio settings (`bufferDurationSeconds`, `captureMode`, `captureDeviceId`, `captureProcessId`, `followDefaultDevice`, `saveReplayHotkey`, `saveReplayHotkeyEnabled`, `autoOpenEditorOnSave`) live in the `audio-studio` module namespace.

Favorite and recent module lists are sanitized on load and save: empty ids and duplicates are dropped, and the recent list is capped at eight entries.

## Event bus and logging

`EventBus` is a cloneable `tokio::sync::broadcast` channel of typed `HubEvent` values (`SettingsChanged`, `ThemeChanged`, module lifecycle events, audio device/switcher changes, and YouTube player changes). Logging uses `tracing` + `tracing-subscriber` and honors `RUST_LOG`.

## Windows Core Audio design (Phase 2)

The Windows `AudioService` talks to Core Audio:

- `IMMDeviceEnumerator` lists active render endpoints (`EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)`) and reads friendly names from `IPropertyStore` / `PKEY_Device_FriendlyName`
- `GetDefaultAudioEndpoint(eRender, eConsole)` identifies the current default playback device
- `IMMNotificationClient` runs on a dedicated COM thread and forwards add/remove/state/default/property changes
- Undocumented `IPolicyConfig::SetDefaultEndpoint` switches the console, multimedia, and communications roles

Switching is isolated in `crates/audio-service/src/windows_backend/policy_config.rs`. The implementation pairs `CPolicyConfigClient` with `IPolicyConfig` (`SetDefaultEndpoint` at vtable slot 13) and falls back to `CPolicyConfigVistaClient` / `IPolicyConfigVista` (slot 12). After a switch it confirms `GetDefaultAudioEndpoint` reports the requested device. The implementation does not use `IAudioEndpointVolume` and does not shell out to PowerShell or other executables.

The audio switcher keeps Device A, Device B, a fallback device, and a global shortcut. Toggle behavior:

1. If Device A is the current default, switch to Device B
2. If Device B is the current default, switch to Device A
3. Otherwise switch to Device A, or Device B when Device A is unavailable

If a preferred device disappears, the controller attempts the fallback when it is available and otherwise reports a clear error. The UI and tray refresh from `audio-switcher://changed` events instead of polling.

## YouTube independent routing design (Phase 3)

YouTube playback must not change the system-wide default device.

### Playback

The React view loads YouTube's official IFrame Player API (`https://www.youtube.com/iframe_api`) and hosts a standard embed. The hub never downloads media, extracts streams, bypasses DRM, or circumvents ads. Custom Fluent controls call the documented IFrame methods (`playVideo`, `pauseVideo`, `seekTo`, `setVolume`, `mute`).

### Per-process routing

Windows Settings → App volume and device preferences stores a per-application playback endpoint through the undocumented WinRT class `Windows.Media.Internal.AudioPolicyConfig`. The hub activates that factory with `RoGetActivationFactory` and probes these IIDs:

| IID | Builds |
| --- | --- |
| `{ab3d4648-e242-459f-b02f-541c70306324}` | Windows 10 21H2 / Windows 11 21H2 and later |
| `{2a59116d-6c4f-45e0-a74f-707e3fef9258}` | Windows 10 1803 through 21H1 |
| `{32aa8e18-6496-4e24-9f94-b800e7eccc45}` | Windows 10 1709-era interface reported by some builds |

The implementation first asks `IInspectable::GetIids` for the factory's last IID, then falls back to the table above. That probe is required because Microsoft changed the IID without a public contract, and because Windows Server builds do not line up cleanly with consumer build numbers.

`SetPersistedDefaultAudioEndpoint` / `GetPersistedDefaultAudioEndpoint` live at vtable slots 25 and 26 after `IUnknown`, `IInspectable`, and 19 unused methods. The hub sets `eMultimedia`, `eConsole`, and `eCommunications` for `eRender`. Device ids from `IMMDevice::GetId` are packed as:

```
\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{guid}#{e6327cad-dcec-4949-ae8a-991e976a79d2}
```

Clearing a route passes a null device HSTRING so the process follows the Windows default again. None of these calls use `IPolicyConfig::SetDefaultEndpoint`.

### WebView2 audio attribution

WebView2 uses the Edge/Chromium process model. Audio is rendered by `msedgewebview2.exe`, typically the utility subprocess whose command line contains `--type=utility --utility-sub-type=audio.mojom.AudioService`. Helpers that share a user-data folder share one Audio service. The volume mixer therefore labels the session "Microsoft Edge WebView2" rather than "Windows Utils".

The router does **not** target every `msedgewebview2.exe` on the machine. It:

1. Walks descendants of the current host process
2. Collects the WebView2 `audio.mojom.AudioService` helper in that tree
3. Adds Core Audio session PIDs that belong to the same tree, scanning every active render endpoint so a session that already moved off the default device is still found
4. Leaves the Tauri host PID and non-audio WebView2 helpers unrouted so `GetDefaultAudioEndpoint` in the hub continues to report the Windows default

That keeps the player's persisted endpoint independent of the Windows default and avoids binding unrelated apps. A remaining Windows limitation is that persisted app routing is keyed by process identity; shutdown therefore clears the player's overrides so a leftover `msedgewebview2.exe` policy cannot linger after the hub exits.

The main Tauri window hosts both the hub UI and the YouTube embed, so they share one WebView2 process group. The hub UI itself plays no audio, so routing that group only affects the player. A second user-data folder would isolate a dedicated player environment, at the cost of a second browser process group and a more complex window layout.

### Restore, fallback, and lifetime

- On startup the controller restores `rememberedOutputDevice` when that endpoint is still active.
- If the remembered device is missing, playback falls back to the current Windows default and the UI shows a non-blocking banner. The remembered id is kept so a later reconnect can restore it.
- `AudioService` device-change events re-evaluate the binding. Changing the Windows default device does not rewrite the player's persisted endpoint.
- A short background refresh routes newly discovered WebView2 audio PIDs after the first play command. Already-routed PIDs are left alone so playback is not interrupted.
- Exit clears every routed PID.

## Audio Studio Instant Replay (Milestone 1)

Audio Studio captures into a lock-free rolling buffer and never writes disk during capture. The internal format is 48 kHz stereo `f32`. Save Replay snapshots the buffer without stopping capture and writes a 32-bit float WAV on a worker thread under `%APPDATA%\WindowsUtils\audio\originals\`.

Capture modes:

- **System Output**: shared-mode WASAPI loopback on a selected render device, with optional follow-default rebind
- **Individual Application**: `ActivateAudioInterfaceAsync` process loopback for a root PID and its child tree
- **Microphone**: WASAPI capture on a selected input endpoint

The host shortcut registry maps `AudioSwitcherToggle` and `AudioStudioSaveReplay` independently, rejects duplicate combinations, and unregisters every shortcut on exit. Capture never changes the Windows default playback or recording device.

## Audio Studio Clip Editor (Milestone 2)

Clip metadata lives in `%APPDATA%\WindowsUtils\audio\audio-library.db` with the same WAL, foreign-key, and versioned-migration pattern as `settings.db`. Files stay under `%APPDATA%\WindowsUtils\audio\` in `originals\`, `clips\`, `imports\`, and `exports\`. Instant Replay saves register automatically, and existing WAVs in `originals\` are indexed on startup. Missing files keep their library rows and surface a `missing` status.

Imports decode through Symphonia (WAV, MP3, OGG, FLAC, AAC/M4A) into 48 kHz stereo `f32`, resampling with Rubato when needed. Edits are a non-destructive recipe: trim, cut, split, gain, fade-in, and fade-out. Original recordings stay untouched until the user deletes a clip. Save, Save As, and Export render the recipe; preview playback applies it live through a dedicated WASAPI engine. Waveform peaks are multi-resolution min/max arrays computed off the audio thread so the canvas never receives raw PCM.

When **Auto-open in editor on save** is enabled, Save Replay (button or hotkey) opens the Clip Editor with the new recording.

## Audio Studio Soundboard (Milestone 3)

The soundboard mixer lives in `crates/audio-engine` and plays pre-decoded 48 kHz stereo `f32` clip buffers from a fixed voice pool. Control commands are queued off the WASAPI thread. The render path applies per-button and master gain ramps, overlap modes (`AllowOverlap`, `StopPrevious`, `PreventDuplicate`), and soft-clipping on the summed output. Milestone 4 can pull those mixed frames through the same render API. Local playback uses a selected WASAPI render device, or the current default, and never changes the Windows default device. A mock sink drives deterministic tests.

Pages, buttons, and soundboard settings are stored in `audio-library.db` through an idempotent second migration that leaves existing clip rows untouched. Button and Stop All hotkeys register through the host shortcut registry, including conflict checks against Audio Switcher, Instant Replay, and other soundboard buttons. Missing clip files keep the button on the board and surface a missing-clip indicator.

## Audio Studio Real-Time Mixer (Milestone 4)

The mixer lives in `crates/audio-engine` and runs on dedicated background threads independently of the UI. A WASAPI capture thread converts the selected microphone to 48 kHz stereo `f32` and writes a lock-free ring. The mixer thread pulls those frames, pulls soundboard audio through the Milestone 3 render API, applies independent mic / soundboard / master volume and mute with gain ramps, meters peak and RMS, detects clipping, and optionally soft-limits the master bus. Mixed frames are published through a downstream `MixedOutputTap` so Milestone 5 can attach a virtual microphone without rewriting the mixer. Optional local monitoring renders to a selected physical output. Soundboard direct playback pauses while the mixer is running so clips do not double-play. Monitoring the live microphone warns about feedback, and matching virtual-cable loops are blocked. Mixer settings persist in `audio-library.db` through an idempotent third migration. Capture and render never change the Windows default devices.

## Audio Studio Virtual Microphone (Milestone 5)

The virtual microphone does not install a kernel driver. `VirtualMicEngine` pulls mixed frames from `MixedOutputTap`, holds them in a bounded drift buffer, converts 48 kHz stereo `f32` to the selected cable endpoint mix format, and renders with WASAPI shared mode on a dedicated thread. Known cables (VB-Audio Virtual Cable, Cable A/B, VoiceMeeter, Hi-Fi Cable, and VAC `Line N`) are detected by friendly name or hardware ID. Any render endpoint can also be chosen manually. Status is Not Installed, Installed but Not Connected, Connected & Streaming, Device Disconnected, or Error. Device reconnect uses Core Audio endpoint notifications. Settings persist in `audio-library.db` through an idempotent fourth migration. The path never changes the Windows default playback or recording device, and the rest of Audio Studio keeps working when no cable is present.

## Audio Studio polish (Milestone 6)

Clip speed, pitch, and gain stay in the non-destructive `EditRecipe` JSON stored with each library row. Old recipes deserialize with defaults (`speed = 1`, preserve pitch on, zero pitch offset). Rendering applies trim/cut, then speed (WSOLA when pitch is preserved, cubic varispeed otherwise), then duration-preserving pitch shift, then the existing gain and fades. Preview, save, export, waveform peaks, and soundboard PCM caches all share that renderer. Soundboard decoded buffers use an LRU/size cap and drop when a clip's `updated_at` stamp changes. Offline renders run off the UI thread and cancel when a newer recipe arrives.

A compact always-on-top soundboard window remembers geometry in `audio-library.db`. Tray items cover Save Instant Replay, capture start/stop, mixer start/stop, virtual mic toggle, Stop All, and the compact window, while keeping the existing Audio Switcher entries. Device-change events retry soundboard, preview, mixer monitor, capture, and virtual mic endpoints without changing Windows defaults.

## GitHub Releases updater (Phase 4)

The host checks GitHub Releases through `tauri-plugin-updater`:

- Stable channel: `https://github.com/tyler3497/windows-utils/releases/latest/download/latest.json`
- Preview channel: newest non-draft GitHub Release, including prereleases
- Startup checks honor `updates.checkOnStartup` in SQLite
- `updates.autoDownload` downloads, verifies, and installs without a second click; otherwise the UI notifies and waits for **Install & Restart**
- Downloads land in a temporary directory and are signature-checked before the installer runs, so a failed update cannot replace `%APPDATA%\WindowsUtils\settings.db`

Until a real minisign public key replaces `REPLACE_WITH_TAURI_SIGNING_PUBLIC_KEY` in `tauri.conf.json`, update checks return `Unconfigured` instead of contacting GitHub.

## IPC surface

| Command | Purpose |
| --- | --- |
| `get_module_catalog` | Registered modules plus settings schemas |
| `list_modules` | Registered module list |
| `get_settings` / `update_settings` | Centralized app settings |
| `toggle_favorite_module` | Add or remove a Dashboard / nav favorite |
| `record_recent_module` | Push a module id onto the recently used list |
| `get_theme` / `set_theme` | Theme preference |
| `get_module_settings` / `set_module_settings` | Per-module JSON settings |
| `health` / `diagnostics` | Hub status for Dashboard and About |
| `validate_youtube_url` | Parse and validate a YouTube URL |
| `list_audio_devices` | Active playback devices |
| `get_audio_switcher_state` | Current output, A/B/fallback slots, shortcut status |
| `toggle_audio_output` | Device A / Device B / fallback toggle |
| `select_audio_device` | Manual selection of any active playback device |
| `get_youtube_player_state` | Player devices, bound output, volume, fallback notice |
| `select_youtube_output_device` | Bind the player to a playback device without changing the Windows default |
| `set_youtube_volume` | Persist player volume |
| `refresh_youtube_audio_routing` | Re-discover WebView2 audio PIDs and re-apply the binding |
| `clear_youtube_fallback_notice` | Dismiss the disconnect fallback banner |
| `get_audio_studio_state` | Instant Replay status, devices, apps, recordings |
| `start_audio_studio_capture` / `stop_audio_studio_capture` | Start or stop rolling capture |
| `pause_audio_studio_capture` / `resume_audio_studio_capture` | Pause or resume writing to the buffer |
| `clear_audio_studio_buffer` | Drop buffered audio without stopping capture |
| `set_audio_studio_buffer_duration` | Change the 5–300 second replay window |
| `set_audio_studio_capture_source` | Switch system, application, or microphone capture |
| `save_audio_studio_replay` | Snapshot the buffer, write a WAV, and register the clip |
| `refresh_audio_studio_sources` | Re-enumerate devices and audio-producing apps |
| `get_audio_clip_editor_state` | Clip library, selection, categories, and preview transport |
| `select_audio_clip` / `import_audio_clip` | Load a library clip or import an audio file |
| `update_audio_clip_meta` / `update_audio_clip_recipe` | Rename, describe, categorize, or edit a clip |
| `save_audio_clip` / `save_audio_clip_as` / `split_audio_clip` / `delete_audio_clip` | Persist, duplicate, split, or delete a clip |
| `export_audio_clip` | Render the edit recipe to WAV or OGG |
| `get_audio_waveform` | Multi-resolution peaks for the visible timeline |
| `play_audio_preview` / `pause_audio_preview` / `stop_audio_preview` / `seek_audio_preview` | Preview transport |
| `set_audio_preview_selection` / `preview_audio_selection` | Selection preview |
| `get_audio_mixer_state` | Mixer status, controls, meters, devices, and feedback warning |
| `start_audio_mixer` / `stop_audio_mixer` | Start or stop the real-time mixer |
| `update_audio_mixer_controls` | Persist and apply mixer volumes, mutes, limiter, devices, and monitoring |
| `clear_audio_mixer_clips` | Reset sticky clip indicators |
| `refresh_audio_mixer_devices` | Re-enumerate mixer input and monitor devices |
| `get_audio_virtual_mic_state` | Virtual microphone status, cable list, meter, and setup hints |
| `update_audio_virtual_mic_settings` | Persist enable, target cable, and sample-rate preference |
| `reconnect_audio_virtual_mic` | Re-open the selected cable endpoint |
| `refresh_audio_virtual_mic_devices` | Re-enumerate cables and render endpoints |
| `check_for_updates` | Query GitHub Releases and return structured updater status |
| `install_update` | Download, verify, and apply a pending signed update |
| `get_update_status` | Last updater result, used when the UI loads after a startup check |

## Isolation, shutdown, and UI lifetime

Backend module init and shutdown run inside `catch_unwind`. IPC commands return structured errors instead of panicking. The frontend wraps Dashboard, Settings, About, and every module view in `ErrorBoundary`.

On process exit the host:

1. Clears YouTube per-process audio routing and stops the binding refresh loop
2. Stops Audio Studio capture, mixer, soundboard, preview, and worker threads
3. Unregisters the Core Audio `IMMNotificationClient` and joins the monitor thread
4. Shuts down initialized modules
5. Checkpoints the SQLite WAL (`PRAGMA wal_checkpoint(TRUNCATE)`)
6. Unregisters global shortcuts and removes the tray icon

React views subscribe through `subscribeSafely`, which unregisters Tauri listeners even if unmount happens before `listen()` resolves. The YouTube seek timer runs only while playback is active.

## Phase 3 verification

Automated on Windows:

- `IAudioPolicyConfigFactory` activation and IID probe
- `SetPersistedDefaultAudioEndpoint` / `GetPersistedDefaultAudioEndpoint` round-trip for the test process, with cleanup
- Confirmation that the round-trip does not change `GetDefaultAudioEndpoint`
- Unit tests for URL parsing, remembered-device restore, disconnect fallback, reconnect restore, and mock router state transitions

Verified on this Windows Server 2022 build 20348 VM:

- The factory activated with downlevel IID `{2a59116d-6c4f-45e0-a74f-707e3fef9258}`, which is why the router probes IIDs instead of trusting the build number
- After starting Windows Audio and installing a virtual cable endpoint, the Set/Get round-trip succeeded and left the default device unchanged
- The running hub used user-data folder `%LOCALAPPDATA%\WindowsUtils\EBWebView`
- After official IFrame playback started, Core Audio attributed the session to `msedgewebview2.exe` with `--utility-sub-type=audio.mojom.AudioService`
- The host, WebView2 browser process, and Audio service PID all received the persisted endpoint; a renderer PID did not
- WebView2 Tracking Prevention blocked YouTube storage and caused `/youtubei/v1/player` 403s until `TrackingPrevention` was added to the existing disabled-feature browser args

Spot-check with two physical outputs (headphones + speakers):

- Play a video, bind the player to headphones, and confirm the rest of Windows still uses speakers
- Change the Windows default with Audio Switcher and confirm the player stays on headphones
- Unplug the player device and confirm the fallback banner plus default-device playback
- Restart the hub and confirm the remembered output is restored
