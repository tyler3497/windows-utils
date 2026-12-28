# Discord Input Profile feasibility (Stage 1)

This document records the Stage 1 investigation of whether Discord's microphone **Input Profile** (`Voice Isolation` vs `Studio`) can be changed while Discord is in the background and a game is running in borderless fullscreen.

The experimental module is **Discord Voice Profiles (Experimental)**. Stage 1 implements detection, hotkeys, accessibility inspection, safety monitoring, diagnostics, and documentation. It does **not** switch Input Profile. Switching stays gated until a signed-in Discord client confirms a supported, non-disruptive method.

## Safety rules

The module never:

- Brings Discord to the foreground, or minimizes, maximizes, restores, or activates a Discord window
- Changes the active foreground window or steals keyboard/mouse focus
- Sends simulated mouse clicks or keyboard input
- Interacts with the focused game, injects code, patches processes, or bypasses Discord authorization
- Treats a sent command as success without verification

If a focus or foreground change is detected, the operation aborts and the UI reports the failure.

## Environment for this investigation

| Item | Result |
| --- | --- |
| Investigation host | Windows Server 2022 cloud VM used for this Stage 1 implementation |
| Discord desktop installed | No (`%LOCALAPPDATA%\Discord` was absent; no `Discord.exe` process) |
| Signed-in Discord client | Not available on this host |
| Live UIA tree of Voice Isolation / Studio | **Not verified here.** The module ships inspection tools so a signed-in client can be tested directly. |

Because Discord was not installed, Method A findings below combine Chromium/Electron accessibility behavior, Discord UI structure, and the inspection tools built into the module. They are **not** a live confirmation that Input Profile controls are invokable in the background.

## Method A: Windows UI Automation

### How Discord / Chromium exposes UIA

Discord desktop is an Electron/Chromium application (`Chrome_WidgetWin_1`, with `Chrome_RenderWidgetHostHWND` renderer children). Chromium on Windows does **not** build a full renderer accessibility tree unless it detects an assistive client.

Documented Chromium behavior ([Windows accessibility](https://www.chromium.org/developers/accessibility/windows-accessibility/)):

- Chrome does not enable accessibility for the main web area by default unless it detects a screen reader or other advanced assistive technology.
- `--force-renderer-accessibility` forces the tree, but that requires relaunching Discord and is unsuitable while a game is running.

Runtime activation without relaunch, used by common UIA tools:

- `WM_GETOBJECT` with `OBJID_CLIENT` sent to `Chrome_RenderWidgetHostHWND`
- A UIA client querying the window, which can make `UiaClientsAreListening()` true

Stage 1 inspection sends `WM_GETOBJECT` to Discord render widgets, then walks the UIA control tree. It does **not**:

- Call `SetForegroundWindow`, `ShowWindow`, `SetFocus`, or `AttachThreadInput`
- Set the system-wide `SPI_SETSCREENREADER` flag
- Invoke, select, or toggle controls
- Inject mouse or keyboard input

`WM_GETOBJECT` is an accessibility query, not synthetic game input. The safety monitor still records foreground HWND/PID/title, keyboard focus, and Discord activation before and after. If any of those change, inspection aborts.

### Settings UI vs closed vs minimized

Discord's Input Profile controls live in **User Settings → Voice & Video**. Expected discovery states:

| Discord state | Expected UIA result | Stage 1 handling |
| --- | --- | --- |
| Settings closed | Voice Isolation / Studio typically absent from the tree | Report not found; do not open Settings |
| Settings open on Voice & Video | Controls may appear if Chromium accessibility is awake | Inspection can search names and patterns |
| Minimized / tray | Chromium often hides or sparsifies the tree | Detection still finds the process; inspection reports a sparse tree |
| Background, not foreground | Tree may be readable without activation if accessibility is awake | This is the case the PoC is built to test |

Opening Settings would require foreground interaction or simulated input. Stage 1 refuses that path.

### Patterns and selection state

The inspector records, for each discovered element:

- Name, automation id, class, control type
- `InvokePattern`, `SelectionItemPattern`, `TogglePattern`, `SelectionPattern`
- `SelectionItemPattern.CurrentIsSelected` when available

A current profile is shown as active **only** when exactly one of Voice Isolation or Studio reports `isSelected = true`. If selection state cannot be read, the UI shows **Not verified**.

### Background interaction

The non-mutating probe:

1. Captures foreground/focus
2. Wakes Chromium accessibility if needed
3. Reads names and pattern availability
4. Captures foreground/focus again
5. Aborts if the game lost foreground or keyboard focus

Invoking a control is **not** attempted in Stage 1. Discovering an element does not prove it can be used safely in the background. Chromium/UIA invoke paths can still change focus even when the element is found.

### Method A conclusion

| Question | Stage 1 finding |
| --- | --- |
| Can Discord windows be located? | Yes, when Discord is running |
| Can the UIA tree be queried without activating Discord? | The module does this; Chromium may still return a sparse tree until accessibility wakes |
| Are Voice Isolation / Studio always discoverable? | Unlikely while Settings is closed; live confirmation required |
| Can selection state be read? | Only if those elements expose `SelectionItemPattern` |
| Can they be switched without focus change? | **Not verified.** Switching remains disabled |
| Live result on this VM | Discord was not installed, so the signed-in Settings tree was not observed |

Use **Inspect Discord accessibility tree** and **Test background accessibility interaction** on a signed-in client to collect the missing evidence.

## Method B: Discord IPC / RPC

Official docs: [Discord RPC](https://docs.discord.com/developers/topics/rpc)

Local IPC uses named pipes `\\.\pipe\discord-ipc-0` … `discord-ipc-9`. Commands require authentication. Unauthenticated clients receive error `4006`. `AUTHORIZE` shows an in-Discord modal. Stage 1 never calls `AUTHORIZE`, never bypasses approval, and never logs tokens.

### Documented voice settings

`GET_VOICE_SETTINGS` / `SET_VOICE_SETTINGS` document these fields only:

- `input` (`device_id`, `volume`, `available_devices`)
- `output` (`device_id`, `volume`, `available_devices`)
- `mode` (`PUSH_TO_TALK` / `VOICE_ACTIVITY`, threshold, PTT shortcut, delay)
- `automatic_gain_control`
- `echo_cancellation`
- `noise_suppression`
- `qos`
- `silence_warning`
- `deaf`
- `mute`

There is **no** documented field for:

- Input Profile
- Voice Isolation
- Studio
- Custom profile

`noise_suppression` is a boolean. Discord's Input Profile is a higher-level preset:

- **Voice Isolation**: Krisp-oriented voice processing
- **Studio**: processing bypassed
- **Custom**: individual controls

Toggling `noise_suppression` is **not** equivalent to selecting Voice Isolation or Studio. `SET_VOICE_SETTINGS` also locks voice settings to the controlling RPC app and restores them when that app disconnects, which is unsuitable for a persistent user profile change.

The module's **Probe Discord RPC** action:

1. Looks for Discord IPC pipes
2. Connects and performs the documented handshake with a probe client id
3. Attempts `GET_VOICE_SETTINGS` without authorizing
4. Records whether an Input Profile field is present
5. Never sends `SET_VOICE_SETTINGS`

### Method B conclusion

Documented Discord RPC **cannot** select Voice Isolation or Studio. Even `noise_suppression` is a different setting, requires authorization, and is not a supported Input Profile API. Method B is unsupported for this task.

## Method C: Other supported background methods

| Mechanism | Finding |
| --- | --- |
| Discord keybinds | Official actions include mute, deafen, PTT, overlay, streamer mode. There is no Input Profile keybind. |
| Discord Social SDK `GetVoiceSettings` | Read-only snapshot of mute, deaf, input mode, volumes, AGC, echo cancellation, noise suppression/cancellation. No Input Profile selector. Requires an approved SDK integration and a running client. |
| Legacy Game SDK | Voice APIs cover lobby voice, mute/deaf, VAD/PTT. No Input Profile API. SDK deprecated. |
| Overlay `OpenVoiceSettings` | Opens Discord UI, which would interfere with a game. |
| CLI | Discord desktop has no supported CLI for Input Profile. |
| Config files | Settings live in Chromium/Electron storage, not a supported public config API. Editing them would be unsupported and unsafe while Discord is running. |
| `discord://` URLs | No documented Input Profile URL. |

Rejected approaches, per the safety rules:

- Simulated mouse/keyboard
- UI Automation invoke that requires foregrounding Discord
- Undocumented internal APIs
- Memory inspection or writes
- DLL injection or process patching
- Authorization bypass

### Method C conclusion

No supported background API, keybind, CLI, or config mechanism currently exposes Input Profile switching.

## Stage 1 implementation map

| Responsibility | Location |
| --- | --- |
| Module registration | `crates/discord-profiles` |
| Detection, UIA, RPC probe, safety, RegisterHotKey | `crates/discord-profiles-service` |
| Profile manager pipeline | `crates/discord-profiles/src/profile_manager.rs` |
| UI | `src/modules/discord-profiles/DiscordProfilesView.tsx` |
| Default hotkeys | `Ctrl+Alt+F9` Voice Isolation, `Ctrl+Alt+F10` Studio |

Hotkeys use a dedicated `RegisterHotKey` thread so they do not share the Audio Switcher's Tauri global-shortcut registration. They work while another app has focus, report registration conflicts, can be disabled, and unregister on exit. They do not synthesize input.

The profile manager:

1. Receives a hotkey or UI request
2. Identifies the target profile
3. Checks that Discord is running
4. Checks backend availability
5. Inspects the current profile if possible
6. Attempts a change only through the isolated backend trait
7. Verifies the result
8. Updates the active-profile indicator only after verification
9. Reports failure if verification is unavailable or unsuccessful

Stage 1 backends return `command_sent = false` and `verification_succeeded = false` for switch attempts.

## How to collect live evidence

On a machine with a signed-in Discord desktop client:

1. Start Windows Utils and open **Discord Voice Profiles (Experimental)**
2. Run **Test Discord detection**
3. Leave Discord in the background and run **Inspect Discord accessibility tree**
4. Repeat with Discord Settings closed, then with Voice & Video open (opened manually, not by this module)
5. Run **Test background accessibility interaction** and confirm the game/foreground app stays focused
6. Run **Probe Discord RPC** and confirm Input Profile is still absent
7. Run **Test profile switching** and confirm the module refuses to claim success
8. Review **View diagnostic logs**

Do not treat a discovered control as switchable until a later stage proves invoke/select does not change the foreground window or keyboard focus.
