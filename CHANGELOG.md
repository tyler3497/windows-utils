# Changelog

## 0.2.1

Audio Studio fixes and UI polish:

- Compact soundboard window opens without freezing the hub, renders in production builds, and stays independently closable
- Clip Editor transport bar with skip, play/pause, stop, loop, play-selection, zoom icons, time readout, and Space/Home/End shortcuts
- Clip gain up to +1000 dB with a warning above +12 dB, numeric entry, and finite hard-clipped renders
- Soundboard button and master volume up to 500%, defaulting to 100%
- Instant Replay buffer from 5 seconds to 5 minutes, with presets, mm:ss display, and a memory warning above 60 MB
- Soundboard play controls stay visible and disable when idle, including in the compact window
- App-wide Fluent polish: consistent icons, disabled transport states, tooltips, and tighter layouts

## 0.2.0

Audio Studio polish and release:

- Clip Editor speed (preserve-pitch time-stretch or varispeed), pitch, and dB gain with peak normalize
- Compact always-on-top soundboard window with remembered size and position
- Tray actions for Instant Replay, mixer, virtual mic, Stop All, and the compact soundboard
- Audio Settings tab for replay defaults, capture source, hotkeys, storage folder, and export format
- Device reconnect handling, bounded soundboard/peak caches, cancellable offline renders, and shutdown cleanup
