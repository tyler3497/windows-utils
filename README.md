# Windows Utils

A modern, lightweight, modular Windows 10/11 desktop utility hub built with **Rust**, **Tauri 2**, **React**, **TypeScript**, and **Tailwind CSS**.

The hub ships three isolated modules today: an audio output switcher, a YouTube player that can use a different playback device from the rest of Windows, and Audio Studio. Navigation, Dashboard cards, and Settings sections are built from the registered module catalog, so a new utility appears automatically once it is registered.

## Features

- Fluent-inspired shell with Dashboard, Settings, About, and per-module views
- Light, dark, and system themes persisted in SQLite
- Dashboard favorites, recently used modules, Audio Switcher quick controls, and update status
- Audio Switcher: enumerate playback devices, toggle Device A / Device B, global shortcut, tray menu, and fallback when a device disconnects
- YouTube Player: official IFrame playback with independent per-process output routing
- Audio Studio: Instant Replay, Clip Editor with speed/pitch/volume tools, soundboard with an optional compact window, live mixer, virtual microphone, and Audio Settings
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
    audio-engine/           WASAPI capture and playback, rolling buffer, soundboard, mixer, format conversion
    audio-studio/           Module 3: Audio Studio Instant Replay, clip library, editor, soundboard, and mixer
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

Audio Studio keeps Instant Replay, clip editing, soundboard playback, mixing, and virtual microphone routing in one module. None of these paths change the Windows default playback or recording device.

- **Instant Replay** keeps a rolling 5 second to 5 minute buffer from system output, one application, or a microphone. Save Replay writes a WAV and registers the clip.
- **Clip Editor** stores a non-destructive recipe: trim, cut, split, fades, gain, speed, and pitch. Speed is 0.5×–2.0× with **Preserve pitch** (WSOLA time-stretch) or **Varispeed** (pitch follows speed). Pitch covers ±12 semitones plus cents without changing duration. Volume is a dB control from -60 to +1000 with a warning above +12 dB, plus peak normalize. Preview, Save, Save as new clip, WAV/OGG export, waveform duration, and soundboard buffers all use the rendered recipe. Original recordings stay untouched.
- **Soundboard** plays pre-decoded clips from pages and buttons, with hotkeys, overlap modes, and Stop All. An optional always-on-top compact window can be opened from the Soundboard tab or the tray.
- **Mixer** combines the live microphone and soundboard with meters, mute, and an optional limiter. Local monitoring never changes the Windows default device.
- **Virtual Microphone** sends the mixer output to a virtual audio cable so other apps can select that cable as their input. Setup notes are below.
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

## Virtual Microphone setup (Virtual Audio Cable)

Audio Studio can mix your physical microphone with soundboard clips and expose that mix as a Windows recording device. Windows does not let a normal desktop app create a kernel microphone, so the mixer renders into the **playback** side of an installed virtual audio cable. Discord, OBS, and games then select the cable's **recording** side as their microphone.

This app does **not** bundle or redistribute any cable driver. Install a cable yourself from the vendor.

### What you need

- A virtual cable such as [VB-Audio Virtual Cable](https://vb-audio.com/Cable/) (donationware).
- Audio Studio Mixer running, with your physical microphone selected.
- The cable selected in the **Virtual Microphone** tab.

Typical VB-CABLE names:

| Role | Windows name | Who uses it |
| --- | --- | --- |
| Playback / render | `CABLE Input` | Windows Utils writes the mix here |
| Recording / capture | `CABLE Output` | Discord, OBS, and games select this as the mic |

### Install VB-Audio Virtual Cable

1. Download VB-CABLE from the official page: [https://vb-audio.com/Cable/](https://vb-audio.com/Cable/).
2. Unzip the archive, right-click the setup program, and choose **Run as administrator**.
3. Finish the installer and **reboot**. The cable endpoints usually appear only after a restart.
4. Open Windows **Settings → System → Sound** and confirm **CABLE Input** is listed under Output and **CABLE Output** is listed under Input.

VB-CABLE is donationware. If you keep using it, consider donating on the VB-Audio site. Do not download the driver from third-party mirrors.

### Optional: rename the devices

In Windows Sound settings, open **CABLE Input** and **CABLE Output** and rename them to something obvious such as `Windows Utils Mix` and `Windows Utils Mic`. The Virtual Microphone tab still detects the cable by hardware ID if the friendly name changes.

### Set the cable format to 48 kHz

The mixer runs at 48 kHz stereo. In Windows Sound settings:

1. Open **CABLE Input** → format, and choose **2 channel, 48000 Hz**.
2. Open **CABLE Output** → format, and choose the same 48 kHz format.

The Virtual Microphone tab can match the device or request 44.1 / 48 kHz. The cable's own format is still controlled by Windows. If the preference and the cable disagree, the app converts the audio and shows a mismatch warning.

### Select the cable in Audio Studio

1. Open **Audio Studio → Audio Mixer**, choose your physical microphone, and start the mixer.
2. Open **Audio Studio → Virtual Microphone**.
3. Select **CABLE Input** (or the matching VoiceMeeter / VAC render device). You can also pick any other render endpoint manually.
4. Leave **Output sample rate** on **Match Device**, or choose 48 kHz after setting the cable format.
5. Turn on **Enable virtual microphone**. The status should become **Connected & Streaming**, and the level meter should move when you talk or play a soundboard clip.
6. If the cable disappears, use **Reconnect**. The app also reconnects automatically when the endpoint comes back.

Keep your real speakers and physical microphone as the Windows default devices. Windows Utils never changes those defaults.

### Select the cable in Discord, OBS, and games

- **Discord:** User Settings → Voice & Video → Input Device → **CABLE Output**.
- **OBS:** Add an Audio Input Capture source and choose **CABLE Output**.
- **Games:** pick **CABLE Output** (or your renamed capture device) as the voice-chat microphone.

The Virtual Microphone tab shows the capture-side name to select, for example: *In Discord, choose `CABLE Output` as your Input Device.*

Discord tips:

- Turn off **Noise Suppression**, **Echo Cancellation**, and **Krisp** if soundboard audio is chopped or gated. Those processors treat music and effects as noise.
- Disable automatic input sensitivity if Discord keeps cutting the mix, then set the input volume so speech and clips stay below clipping.
- Leave Discord's output device on your real headphones or speakers, not on the cable.

### Keep Windows default devices unchanged

Do **not** set `CABLE Input` as the Windows default playback device, and do **not** set `CABLE Output` as the Windows default recording device, unless you intentionally want every app to use the cable. Leave speakers/headphones and your physical microphone as the defaults. Only Discord, OBS, or the game should select the cable capture device.

### Troubleshooting

**No audio in Discord**

- Confirm the mixer is running and the Virtual Microphone status is **Connected & Streaming**.
- Confirm Discord's Input Device is **CABLE Output**, not `CABLE Input` and not your physical mic.
- Talk into the physical microphone selected in the Audio Mixer, not the cable.
- Click **Reconnect** after installing the cable or changing Windows Sound settings.

**Crackling, chipmunk audio, or a sample-rate warning**

- Set both **CABLE Input** and **CABLE Output** to 48 kHz in Windows Sound settings.
- Set the Virtual Microphone sample rate to **Match Device** or **48 kHz**.
- Close other apps that opened the cable in exclusive mode.

**The cable is missing after a Windows update**

- Reboot once.
- Reinstall VB-CABLE as administrator from [the official site](https://vb-audio.com/Cable/) and reboot again.
- Click **Refresh devices** in the Virtual Microphone tab.

**Hearing yourself, echo, or a feedback loop**

- Do not listen to **CABLE Output** through speakers or by setting the cable as your Windows playback device.
- Do not select **CABLE Output** as the Audio Mixer microphone.
- If you monitor the mixer, monitor a physical headset, not the cable.
- Turn off "Listen to this device" on **CABLE Output** in the classic Sound control panel.

The rest of Audio Studio (replay, editor, soundboard, and mixer) keeps working when no cable is installed. The Virtual Microphone tab then shows **Not Installed** and a short setup card.

### Alternatives

- [VoiceMeeter](https://vb-audio.com/Voicemeeter/) exposes **VoiceMeeter Input** / **VoiceMeeter Output** (and Aux / VAIO3 variants). Select the Input side in Windows Utils and the Output side in Discord.
- VB-Audio Hi-Fi Cable uses **Hi-Fi Cable Input** / **Hi-Fi Cable Output**.
- [Virtual Audio Cable](https://vac.muzychenko.net/en/) by Eugene Muzychenko typically appears as **Line 1**, **Line 2**, and so on. Select the Line render endpoint in Windows Utils and the matching Line recording endpoint in Discord.

### Licensing

VB-Audio Virtual Cable and VoiceMeeter are donationware from VB-Audio. Virtual Audio Cable is commercial software from Eugene Muzychenko. Windows Utils only links to the official download pages and does not ship those installers.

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
