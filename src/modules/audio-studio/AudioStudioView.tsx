import { useCallback, useEffect, useMemo, useState } from "react";
import { AudioMixer } from "./AudioMixer";
import { AudioSettings } from "./AudioSettings";
import { ClipEditor } from "./ClipEditor";
import { Soundboard } from "./Soundboard";
import { VirtualMicrophone } from "./VirtualMicrophone";
import { EmptyState } from "../../components/EmptyState";
import { ShortcutRecorder } from "../../components/ShortcutRecorder";
import { Toggle } from "../../components/Toggle";
import {
  clearAudioStudioBuffer,
  getAudioStudioState,
  getModuleSettings,
  pauseAudioStudioCapture,
  refreshAudioStudioSources,
  resumeAudioStudioCapture,
  saveAudioStudioReplay,
  setAudioStudioBufferDuration,
  setAudioStudioCaptureSource,
  setModuleSettings,
  startAudioStudioCapture,
  stopAudioStudioCapture,
  subscribeAudioStudio,
  subscribeAudioStudioOpenEditor,
  subscribeAudioStudioSaved,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
import type {
  AudioStudioCaptureMode,
  AudioStudioSettings,
  AudioStudioState,
} from "../../types";
import { DEFAULT_AUDIO_STUDIO_SETTINGS } from "../../types";
import type { ModuleViewProps } from "../registry";

const MODE_OPTIONS: { id: AudioStudioCaptureMode; label: string }[] = [
  { id: "systemOutput", label: "System Output" },
  { id: "application", label: "Individual Application" },
  { id: "microphone", label: "Microphone" },
];

export function AudioStudioView(_props: ModuleViewProps) {
  const [state, setState] = useState<AudioStudioState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [tab, setTab] = useState<
    "replay" | "editor" | "soundboard" | "mixer" | "virtualMic" | "settings"
  >("replay");
  const [editorClipId, setEditorClipId] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const next = await getAudioStudioState();
      setState(next);
      setError(next.lastError ?? next.shortcutError);
      if (next.lastNotice) {
        setNotice(next.lastNotice);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
    const unlistenChanged = subscribeSafely(subscribeAudioStudio, (next) => {
      setState(next);
      setError(next.lastError ?? next.shortcutError);
      if (next.lastNotice) {
        setNotice(next.lastNotice);
      }
    });
    const unlistenSaved = subscribeSafely(subscribeAudioStudioSaved, (next) => {
      setState(next);
      if (next.lastSaved) {
        setNotice(`Saved replay ${next.lastSaved.filename}.`);
      }
      if (next.settings.autoOpenEditorOnSave && next.lastSavedClipId) {
        setEditorClipId(next.lastSavedClipId);
        setTab("editor");
      }
    });
    const unlistenOpen = subscribeSafely(subscribeAudioStudioOpenEditor, (clipId) => {
      setEditorClipId(clipId);
      setTab("editor");
    });
    return () => {
      unlistenChanged();
      unlistenSaved();
      unlistenOpen();
    };
  }, [refresh]);

  useEffect(() => {
    if (state?.captureStatus !== "capturing" && state?.captureStatus !== "paused") {
      return undefined;
    }
    const timer = window.setInterval(() => {
      void getAudioStudioState()
        .then((next) => setState(next))
        .catch(() => undefined);
    }, 250);
    return () => window.clearInterval(timer);
  }, [state?.captureStatus]);

  async function run(action: () => Promise<AudioStudioState>) {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      setState(next);
      setError(next.lastError ?? next.shortcutError);
      setNotice(next.lastNotice);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      try {
        setState(await getAudioStudioState());
      } catch {
        // Keep the original action error if the refresh also fails.
      }
      setError(message);
    } finally {
      setBusy(false);
    }
  }

  const settings = state?.settings ?? DEFAULT_AUDIO_STUDIO_SETTINGS;
  const capturing = state?.captureStatus === "capturing";
  const paused = state?.captureStatus === "paused";
  const fillPercent = Math.round((state?.bufferFill ?? 0) * 100);

  const sourceDevices = useMemo(() => {
    if (settings.captureMode === "microphone") {
      return state?.captureDevices ?? [];
    }
    return state?.renderDevices ?? [];
  }, [settings.captureMode, state?.captureDevices, state?.renderDevices]);

  async function persistSettings(next: AudioStudioSettings) {
    const stored = await getModuleSettings("audio-studio");
    await setModuleSettings("audio-studio", { ...stored, ...next });
    return setAudioStudioCaptureSource(next);
  }

  return (
    <div className="stack">
      <div className="page-header">
        <h1>Audio Studio</h1>
        <p>Keep a rolling capture buffer, save instant replays, edit clips, trigger a soundboard, mix live microphone audio, and send the mix to a virtual cable microphone.</p>
      </div>

      <div className="mode-pills">
        <button
          className={`btn ${tab === "replay" ? "primary" : ""}`}
          type="button"
          onClick={() => setTab("replay")}
        >
          Instant Replay
        </button>
        <button
          className={`btn ${tab === "editor" ? "primary" : ""}`}
          type="button"
          onClick={() => setTab("editor")}
        >
          Clip Editor
        </button>
        <button
          className={`btn ${tab === "soundboard" ? "primary" : ""}`}
          type="button"
          onClick={() => setTab("soundboard")}
        >
          Soundboard
        </button>
        <button
          className={`btn ${tab === "mixer" ? "primary" : ""}`}
          type="button"
          onClick={() => setTab("mixer")}
        >
          Audio Mixer
        </button>
        <button
          className={`btn ${tab === "virtualMic" ? "primary" : ""}`}
          type="button"
          onClick={() => setTab("virtualMic")}
        >
          Virtual Microphone
        </button>
        <button
          className={`btn ${tab === "settings" ? "primary" : ""}`}
          type="button"
          onClick={() => setTab("settings")}
        >
          Audio Settings
        </button>
      </div>

      {tab === "editor" ? <ClipEditor initialClipId={editorClipId} /> : null}
      {tab === "soundboard" ? <Soundboard /> : null}
      {tab === "mixer" ? <AudioMixer /> : null}
      {tab === "virtualMic" ? <VirtualMicrophone /> : null}
      {tab === "settings" ? <AudioSettings /> : null}

      {tab === "replay" ? (
      <>
      <section className="card stack">
        <div className="row">
          <h2>Instant Replay</h2>
          <span
            className={`pill ${
              capturing ? "ok" : paused || state?.captureStatus === "error" ? "warn" : ""
            }`}
          >
            {statusLabel(state?.captureStatus)}
          </span>
        </div>
        <p className="muted">
          Capture stays in memory until you save. Clips are written to
          %APPDATA%\WindowsUtils\audio\originals\.
        </p>
        <div>
          <div className="row">
            <span className="muted">
              Buffer {state ? state.bufferSeconds.toFixed(1) : "0.0"}s / {settings.bufferDurationSeconds}s
            </span>
            <span className="muted">{fillPercent}%</span>
          </div>
          <div className="buffer-track" aria-hidden="true">
            <div className="buffer-fill" style={{ width: `${fillPercent}%` }} />
          </div>
        </div>
        <div className="row" style={{ justifyContent: "flex-start", flexWrap: "wrap" }}>
          {!capturing && !paused ? (
            <button
              className="btn primary"
              type="button"
              disabled={busy}
              onClick={() => void run(() => startAudioStudioCapture())}
            >
              Start capture
            </button>
          ) : (
            <button
              className="btn"
              type="button"
              disabled={busy}
              onClick={() => void run(() => stopAudioStudioCapture())}
            >
              Stop
            </button>
          )}
          {capturing ? (
            <button
              className="btn"
              type="button"
              disabled={busy}
              onClick={() => void run(() => pauseAudioStudioCapture())}
            >
              Pause
            </button>
          ) : null}
          {paused ? (
            <button
              className="btn"
              type="button"
              disabled={busy}
              onClick={() => void run(() => resumeAudioStudioCapture())}
            >
              Resume
            </button>
          ) : null}
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(() => clearAudioStudioBuffer())}
          >
            Clear buffer
          </button>
          <button
            className="btn primary"
            type="button"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                const next = await saveAudioStudioReplay();
                if (next.settings.autoOpenEditorOnSave && next.lastSavedClipId) {
                  setEditorClipId(next.lastSavedClipId);
                  setTab("editor");
                }
                return next;
              })
            }
          >
            Save Replay
          </button>
        </div>
      </section>

      {error ? (
        <div className="error-panel" role="alert">
          <p>{error}</p>
          <div className="row" style={{ justifyContent: "flex-start" }}>
            <button className="btn" type="button" onClick={() => void refresh()}>
              Refresh
            </button>
            <button className="btn" type="button" onClick={() => setError(null)}>
              Dismiss
            </button>
          </div>
        </div>
      ) : null}
      {notice ? (
        <div className="banner" role="status">
          {notice}
        </div>
      ) : null}

      <section className="card stack">
        <div className="row">
          <h2>Capture source</h2>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(() => refreshAudioStudioSources())}
          >
            Refresh
          </button>
        </div>
        <div className="mode-pills">
          {MODE_OPTIONS.map((mode) => (
            <button
              key={mode.id}
              className={`btn ${settings.captureMode === mode.id ? "primary" : ""}`}
              type="button"
              disabled={busy}
              onClick={() =>
                void run(() =>
                  persistSettings({
                    ...settings,
                    captureMode: mode.id,
                    captureDeviceId: null,
                    followDefaultDevice: mode.id === "systemOutput",
                  }),
                )
              }
            >
              {mode.label}
            </button>
          ))}
        </div>

        {settings.captureMode === "application" ? (
          <div className="field">
            <label htmlFor="studio-app">Running application</label>
            <select
              id="studio-app"
              value={settings.captureProcessId ?? ""}
              disabled={busy}
              onChange={(event) => {
                const pid = event.target.value ? Number(event.target.value) : null;
                void run(() => persistSettings({ ...settings, captureProcessId: pid }));
              }}
            >
              <option value="">Choose an application</option>
              {(state?.apps ?? []).map((app) => (
                <option key={`${app.exe}-${app.pid}`} value={app.pid}>
                  {app.name} ({app.exe}, PID {app.pid})
                </option>
              ))}
            </select>
            {state && state.apps.length === 0 ? (
              <EmptyState
                title="No audio-producing apps"
                description="Start playback in an app, then refresh. Application capture uses Windows process loopback and does not change the system default device."
              />
            ) : null}
          </div>
        ) : (
          <div className="field">
            <label htmlFor="studio-device">
              {settings.captureMode === "microphone" ? "Input device" : "Output device"}
            </label>
            {settings.captureMode === "systemOutput" ? (
              <div className="row">
                <div>
                  <strong>Follow default output device</strong>
                  <div className="muted">
                    Rebind capture when Windows changes the default playback device. This never
                    changes the Windows default.
                  </div>
                </div>
                <Toggle
                  checked={settings.followDefaultDevice}
                  label="Follow default output device"
                  onChange={(followDefaultDevice) =>
                    void run(() =>
                      persistSettings({
                        ...settings,
                        followDefaultDevice,
                        captureDeviceId: followDefaultDevice ? null : settings.captureDeviceId,
                      }),
                    )
                  }
                />
              </div>
            ) : null}
            <select
              id="studio-device"
              value={
                settings.captureMode === "systemOutput" && settings.followDefaultDevice
                  ? ""
                  : (settings.captureDeviceId ?? "")
              }
              disabled={
                busy || (settings.captureMode === "systemOutput" && settings.followDefaultDevice)
              }
              onChange={(event) => {
                const captureDeviceId = event.target.value || null;
                void run(() =>
                  persistSettings({
                    ...settings,
                    captureDeviceId,
                    followDefaultDevice: false,
                  }),
                );
              }}
            >
              <option value="">
                {settings.captureMode === "microphone"
                  ? "Default microphone"
                  : "Default playback device"}
              </option>
              {sourceDevices.map((device) => (
                <option key={device.id} value={device.id}>
                  {device.name}
                  {device.isDefault ? " (default)" : ""}
                </option>
              ))}
            </select>
            {state && sourceDevices.length === 0 ? (
              <EmptyState
                title={
                  settings.captureMode === "microphone"
                    ? "No input devices"
                    : "No playback devices"
                }
                description="Connect a device, then refresh. On machines without a physical loopback endpoint, install a virtual audio cable and capture that device."
              />
            ) : null}
          </div>
        )}

        <div className="field">
          <label htmlFor="studio-duration">Buffer duration ({settings.bufferDurationSeconds}s)</label>
          <input
            id="studio-duration"
            type="range"
            min={5}
            max={15}
            step={1}
            value={settings.bufferDurationSeconds}
            disabled={busy}
            onChange={(event) => {
              const seconds = Number(event.target.value);
              setState((current) =>
                current
                  ? {
                      ...current,
                      settings: { ...current.settings, bufferDurationSeconds: seconds },
                    }
                  : current,
              );
            }}
            onMouseUp={(event) => {
              const seconds = Number((event.target as HTMLInputElement).value);
              void run(() => setAudioStudioBufferDuration(seconds));
            }}
            onKeyUp={(event) => {
              const seconds = Number((event.target as HTMLInputElement).value);
              void run(() => setAudioStudioBufferDuration(seconds));
            }}
          />
        </div>
      </section>

      <section className="card stack">
        <h2>Save Replay hotkey</h2>
        <div className="row">
          <div>
            <strong>Enable global Save Replay shortcut</strong>
            <div className="muted">Works while the hub is minimized to the tray.</div>
          </div>
          <Toggle
            checked={settings.saveReplayHotkeyEnabled}
            label="Enable Save Replay hotkey"
            onChange={(saveReplayHotkeyEnabled) =>
              void run(() => persistSettings({ ...settings, saveReplayHotkeyEnabled }))
            }
          />
        </div>
        <div className="field">
          <label htmlFor="studio-shortcut">Save Replay shortcut</label>
          <ShortcutRecorder
            id="studio-shortcut"
            value={settings.saveReplayHotkey}
            disabled={!settings.saveReplayHotkeyEnabled}
            onChange={(saveReplayHotkey) =>
              void run(() => persistSettings({ ...settings, saveReplayHotkey }))
            }
          />
          {state?.shortcutError ? <p className="danger-text">{state.shortcutError}</p> : null}
          {state?.shortcutRegistered ? (
            <p className="muted">Shortcut registered.</p>
          ) : settings.saveReplayHotkeyEnabled ? (
            <p className="muted">Shortcut is not registered.</p>
          ) : null}
        </div>
        <div className="row">
          <div>
            <strong>Auto-open in editor on save</strong>
            <div className="muted">
              Open the Clip Editor with the new recording after Save Replay or the global hotkey.
            </div>
          </div>
          <Toggle
            checked={settings.autoOpenEditorOnSave}
            label="Auto-open in editor on save"
            onChange={(autoOpenEditorOnSave) =>
              void run(() => persistSettings({ ...settings, autoOpenEditorOnSave }))
            }
          />
        </div>
      </section>

      <section className="card stack">
        <h2>Saved replays</h2>
        {(state?.recordings ?? []).length === 0 ? (
          <EmptyState
            title="No saved replays yet"
            description="Start capture, wait for the buffer to fill, then choose Save Replay or use the global hotkey."
          />
        ) : (
          <div className="device-list">
            {(state?.recordings ?? []).map((recording) => (
              <div className="device-row" key={recording.path}>
                <div>
                  <strong>{recording.filename}</strong>
                  <div className="muted">
                    {formatTimestamp(recording.timestamp)} · {recording.durationSeconds.toFixed(1)}s ·{" "}
                    {recording.source}
                    {recording.missing ? " · missing" : ""}
                  </div>
                </div>
                {recording.id ? (
                  <button
                    className="btn"
                    type="button"
                    onClick={() => {
                      if (!recording.id) {
                        return;
                      }
                      setEditorClipId(recording.id);
                      setTab("editor");
                    }}
                  >
                    Open in editor
                  </button>
                ) : null}
              </div>
            ))}
          </div>
        )}
      </section>
      </>
      ) : null}
    </div>
  );
}

function statusLabel(status: string | undefined): string {
  switch (status) {
    case "capturing":
      return "Capturing";
    case "paused":
      return "Paused";
    case "recovering":
      return "Recovering";
    case "error":
      return "Error";
    default:
      return "Idle";
  }
}

function formatTimestamp(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) {
    return value;
  }
  return date.toLocaleString();
}
