import { useCallback, useEffect, useState } from "react";
import { ShortcutRecorder } from "../../components/ShortcutRecorder";
import { Toggle } from "../../components/Toggle";
import {
  getAudioSettingsOverview,
  getAudioStudioState,
  getModuleSettings,
  openAudioStudioFolder,
  setAudioStudioBufferDuration,
  setAudioStudioCaptureSource,
  setModuleSettings,
} from "../../lib/ipc";
import type { AudioSettingsOverview, AudioStudioCaptureMode, AudioStudioSettings } from "../../types";
import { DEFAULT_AUDIO_STUDIO_SETTINGS } from "../../types";

const MODE_OPTIONS: { id: AudioStudioCaptureMode; label: string }[] = [
  { id: "systemOutput", label: "System Output" },
  { id: "application", label: "Individual Application" },
  { id: "microphone", label: "Microphone" },
];

export function AudioSettings() {
  const [overview, setOverview] = useState<AudioSettingsOverview | null>(null);
  const [settings, setSettings] = useState<AudioStudioSettings>(DEFAULT_AUDIO_STUDIO_SETTINGS);
  const [status, setStatus] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    const [nextOverview, studio] = await Promise.all([
      getAudioSettingsOverview(),
      getAudioStudioState(),
    ]);
    setOverview(nextOverview);
    setSettings({ ...DEFAULT_AUDIO_STUDIO_SETTINGS, ...studio.settings });
  }, []);

  useEffect(() => {
    void refresh().catch((err: unknown) => {
      setStatus(err instanceof Error ? err.message : String(err));
    });
  }, [refresh]);

  async function persist(next: AudioStudioSettings) {
    setSettings(next);
    try {
      const stored = await getModuleSettings("audio-studio");
      await setModuleSettings("audio-studio", { ...stored, ...next });
      await setAudioStudioCaptureSource(next);
      await setAudioStudioBufferDuration(next.bufferDurationSeconds);
      await refresh();
      setStatus("Saved.");
    } catch (err) {
      setStatus(err instanceof Error ? err.message : String(err));
    }
  }

  return (
    <div className="stack">
      <section className="card stack">
        <h2>Audio Settings</h2>
        <p className="muted">
          Defaults for Instant Replay, capture, export, and the Audio Studio storage folder. Every
          control here persists across restarts.
        </p>
        <div className="field">
          <label htmlFor="audio-settings-duration">
            Replay duration ({settings.bufferDurationSeconds}s)
          </label>
          <input
            id="audio-settings-duration"
            type="range"
            min={5}
            max={15}
            step={1}
            value={settings.bufferDurationSeconds}
            onChange={(event) =>
              setSettings({ ...settings, bufferDurationSeconds: Number(event.target.value) })
            }
            onMouseUp={(event) =>
              void persist({
                ...settings,
                bufferDurationSeconds: Number((event.target as HTMLInputElement).value),
              })
            }
          />
        </div>
        <div className="field">
          <label htmlFor="audio-settings-source">Capture source</label>
          <select
            id="audio-settings-source"
            value={settings.captureMode}
            onChange={(event) =>
              void persist({
                ...settings,
                captureMode: event.target.value as AudioStudioCaptureMode,
              })
            }
          >
            {MODE_OPTIONS.map((mode) => (
              <option key={mode.id} value={mode.id}>
                {mode.label}
              </option>
            ))}
          </select>
        </div>
        <div className="field">
          <label htmlFor="audio-settings-export">Default export format</label>
          <select
            id="audio-settings-export"
            value={settings.defaultExportFormat}
            onChange={(event) =>
              void persist({ ...settings, defaultExportFormat: event.target.value })
            }
          >
            <option value="wav">WAV</option>
            <option value="ogg">OGG</option>
          </select>
        </div>
        <div className="row">
          <div>
            <strong>Storage folder</strong>
            <div className="muted">{overview?.storageFolder ?? "Loading…"}</div>
          </div>
          <button className="btn" type="button" onClick={() => void openAudioStudioFolder()}>
            Open folder
          </button>
        </div>
        <Toggle
          checked={settings.autoOpenEditorOnSave}
          label="Auto-open in editor on save"
          onChange={(autoOpenEditorOnSave) => void persist({ ...settings, autoOpenEditorOnSave })}
        />
      </section>

      <section className="card stack">
        <h2>Hotkeys</h2>
        <p className="muted">Overview of Audio Studio shortcuts and any registration conflicts.</p>
        <div className="field">
          <label htmlFor="audio-settings-hotkey">Save Replay hotkey</label>
          <ShortcutRecorder
            id="audio-settings-hotkey"
            value={settings.saveReplayHotkey}
            disabled={!settings.saveReplayHotkeyEnabled}
            onChange={(saveReplayHotkey) => void persist({ ...settings, saveReplayHotkey })}
          />
        </div>
        <Toggle
          checked={settings.saveReplayHotkeyEnabled}
          label="Enable Save Replay hotkey"
          onChange={(saveReplayHotkeyEnabled) =>
            void persist({ ...settings, saveReplayHotkeyEnabled })
          }
        />
        <div className="device-list">
          {(overview?.hotkeys ?? []).map((hotkey) => (
            <div className="device-row" key={hotkey.action}>
              <div>
                <strong>{hotkey.action}</strong>
                <div className="muted">
                  {hotkey.enabled ? hotkey.shortcut ?? "Not set" : "Disabled"}
                  {hotkey.conflict ? ` · ${hotkey.conflict}` : ""}
                </div>
              </div>
              {hotkey.conflict ? <span className="pill warn">Conflict</span> : null}
            </div>
          ))}
        </div>
        {status ? (
          <p className={status === "Saved." ? "muted" : "danger-text"} role="status">
            {status}
          </p>
        ) : null}
      </section>
    </div>
  );
}
