import { useEffect, useState } from "react";
import { DevicePicker } from "../components/DevicePicker";
import { EmptyState } from "../components/EmptyState";
import { ShortcutRecorder } from "../components/ShortcutRecorder";
import { Toggle } from "../components/Toggle";
import {
  getAudioStudioState,
  getAudioSwitcherState,
  getModuleSettings,
  getYoutubePlayerState,
  listAudioDevices,
  setModuleSettings,
  subscribeAudioStudio,
  subscribeAudioSwitcher,
  subscribeYoutubePlayer,
} from "../lib/ipc";
import { subscribeSafely } from "../lib/subscribe";
import type {
  AppSettings,
  AudioDevice,
  ModuleInfo,
  ModuleSettingsSchema,
  ThemePreference,
  UpdateChannel,
} from "../types";

interface SettingsProps {
  settings: AppSettings;
  modules: ModuleInfo[];
  schemas: Record<string, ModuleSettingsSchema>;
  onSave: (settings: AppSettings) => Promise<void>;
}

export function Settings({ settings, modules, schemas, onSave }: SettingsProps) {
  const [draft, setDraft] = useState(settings);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    setDraft(settings);
  }, [settings]);

  async function persist(next: AppSettings) {
    setDraft(next);
    setSaving(true);
    setMessage(null);
    try {
      await onSave(next);
      setMessage("Settings saved.");
    } catch (err) {
      setMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="stack">
      <div className="page-header">
        <h1>Settings</h1>
        <p>Appearance, startup behavior, updates, and per-module options.</p>
      </div>

      {saving || message ? (
        <div className={`banner ${message && message !== "Settings saved." ? "error-panel" : ""}`} role="status">
          {saving ? "Saving…" : message}
        </div>
      ) : null}

      <section className="card stack">
        <h2>Appearance</h2>
        <div className="field">
          <label htmlFor="theme">Theme</label>
          <select
            id="theme"
            value={draft.theme}
            onChange={(event) =>
              void persist({ ...draft, theme: event.target.value as ThemePreference })
            }
          >
            <option value="system">Use system setting</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </select>
        </div>
      </section>

      <section className="card stack">
        <h2>Startup and tray</h2>
        <SettingToggle
          label="Launch at Windows startup"
          description="Register Windows Utils to start when you sign in. The change applies immediately."
          checked={draft.launchAtStartup}
          onChange={(launchAtStartup) => void persist({ ...draft, launchAtStartup })}
        />
        <SettingToggle
          label="Minimize to tray"
          description="Closing or minimizing the window hides it to the system tray."
          checked={draft.minimizeToTray}
          onChange={(minimizeToTray) => void persist({ ...draft, minimizeToTray })}
        />
        <SettingToggle
          label="Start minimized"
          description="Open the hub minimized, or hidden to the tray when Minimize to tray is enabled."
          checked={draft.startMinimized}
          onChange={(startMinimized) => void persist({ ...draft, startMinimized })}
        />
      </section>

      <section className="card stack">
        <h2>Updates</h2>
        <SettingToggle
          label="Check for updates on startup"
          description="Ask GitHub Releases for a newer signed build when the hub starts."
          checked={draft.updates.checkOnStartup}
          onChange={(checkOnStartup) =>
            void persist({ ...draft, updates: { ...draft.updates, checkOnStartup } })
          }
        />
        <SettingToggle
          label="Download updates automatically"
          description="When an update is found, download, verify, and install it without waiting for Install & Restart. Leave this off to be notified first."
          checked={draft.updates.autoDownload}
          onChange={(autoDownload) =>
            void persist({ ...draft, updates: { ...draft.updates, autoDownload } })
          }
        />
        <div className="field">
          <label htmlFor="channel">Update channel</label>
          <select
            id="channel"
            value={draft.updates.channel}
            onChange={(event) =>
              void persist({
                ...draft,
                updates: { ...draft.updates, channel: event.target.value as UpdateChannel },
              })
            }
          >
            <option value="stable">Stable</option>
            <option value="preview">Preview</option>
          </select>
          <span className="muted">
            Stable follows the latest published GitHub Release. Preview also considers prereleases.
          </span>
        </div>
      </section>

      {modules.map((module) =>
        module.id === "audio-switcher" ? (
          <AudioSwitcherSettingsSection key={module.id} />
        ) : module.id === "youtube-player" ? (
          <YoutubePlayerSettingsSection key={module.id} />
        ) : module.id === "audio-studio" ? (
          <AudioStudioSettingsSection key={module.id} />
        ) : (
          <ModuleSettingsSection
            key={module.id}
            module={module}
            schema={schemas[module.id]}
          />
        ),
      )}

    </div>
  );
}

function SettingToggle({
  label,
  description,
  checked,
  onChange,
}: {
  label: string;
  description: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <div className="row">
      <div>
        <strong>{label}</strong>
        <div className="muted">{description}</div>
      </div>
      <Toggle checked={checked} onChange={onChange} label={label} />
    </div>
  );
}

function AudioSwitcherSettingsSection() {
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [values, setValues] = useState<Record<string, unknown>>({});
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    async function load() {
      try {
        const [stored, nextDevices, state] = await Promise.all([
          getModuleSettings("audio-switcher"),
          listAudioDevices(),
          getAudioSwitcherState(),
        ]);
        if (cancelled) {
          return;
        }
        setValues({
          shortcutEnabled: true,
          globalShortcut: "Ctrl+Alt+A",
          ...stored,
        });
        setDevices(nextDevices);
        if (state.shortcutError) {
          setStatus(state.shortcutError);
        }
      } catch (err) {
        if (!cancelled) {
          setStatus(err instanceof Error ? err.message : String(err));
        }
      }
    }
    void load();
    const unlisten = subscribeSafely(subscribeAudioSwitcher, () => {
      void listAudioDevices()
        .then((nextDevices) => {
          if (!cancelled) {
            setDevices(nextDevices);
          }
        })
        .catch((err: unknown) => {
          if (!cancelled) {
            setStatus(err instanceof Error ? err.message : String(err));
          }
        });
    });
    return () => {
      cancelled = true;
      unlisten();
    };
  }, []);

  async function save(next: Record<string, unknown>) {
    setValues(next);
    try {
      const saved = await setModuleSettings("audio-switcher", next);
      setValues(saved);
      setStatus("Saved.");
    } catch (err) {
      setStatus(err instanceof Error ? err.message : String(err));
    }
  }

  return (
    <section className="card stack">
      <h2>Audio Switcher</h2>
      <div className="field">
        <label htmlFor="audio-device-a">Device A</label>
        <span className="muted">Primary playback device used by the toggle.</span>
        <DevicePicker
          id="audio-device-a"
          value={(values.deviceA as string | null) ?? null}
          devices={devices}
          onChange={(deviceA) => void save({ ...values, deviceA })}
        />
      </div>
      <div className="field">
        <label htmlFor="audio-device-b">Device B</label>
        <span className="muted">Secondary playback device used by the toggle.</span>
        <DevicePicker
          id="audio-device-b"
          value={(values.deviceB as string | null) ?? null}
          devices={devices}
          onChange={(deviceB) => void save({ ...values, deviceB })}
        />
      </div>
      <div className="field">
        <label htmlFor="audio-fallback">Fallback device</label>
        <span className="muted">Used when neither Device A nor Device B is the current output.</span>
        <DevicePicker
          id="audio-fallback"
          value={(values.fallbackDevice as string | null) ?? null}
          devices={devices}
          onChange={(fallbackDevice) => void save({ ...values, fallbackDevice })}
        />
      </div>
      <SettingToggle
        label="Enable global shortcut"
        description="Works while the hub is minimized to the tray. Changes apply immediately."
        checked={Boolean(values.shortcutEnabled ?? true)}
        onChange={(shortcutEnabled) => void save({ ...values, shortcutEnabled })}
      />
      <div className="field">
        <label htmlFor="audio-shortcut">Global shortcut</label>
        <ShortcutRecorder
          id="audio-shortcut"
          value={String(values.globalShortcut ?? "Ctrl+Alt+A")}
          disabled={!Boolean(values.shortcutEnabled ?? true)}
          onChange={(globalShortcut) => void save({ ...values, globalShortcut })}
        />
      </div>
      {devices.length === 0 ? (
        <EmptyState
          title="No playback devices"
          description="Connect an output device to choose Device A, Device B, and a fallback."
        />
      ) : null}
      {status ? (
        <p className={status === "Saved." ? "muted" : "danger-text"} role="status">
          {status}
        </p>
      ) : null}
    </section>
  );
}

function YoutubePlayerSettingsSection() {
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [values, setValues] = useState<Record<string, unknown>>({
    rememberedOutputDevice: null,
    volume: 80,
  });
  const [status, setStatus] = useState<string | null>(null);
  const [boundName, setBoundName] = useState<string | null>(null);
  const [defaultName, setDefaultName] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    async function load() {
      try {
        const [stored, nextDevices, player] = await Promise.all([
          getModuleSettings("youtube-player"),
          listAudioDevices(),
          getYoutubePlayerState(),
        ]);
        if (cancelled) {
          return;
        }
        setValues({
          rememberedOutputDevice: null,
          volume: 80,
          ...stored,
        });
        setDevices(nextDevices);
        setBoundName(player.boundDevice?.name ?? null);
        setDefaultName(player.defaultDevice?.name ?? null);
      } catch (err) {
        if (!cancelled) {
          setStatus(err instanceof Error ? err.message : String(err));
        }
      }
    }
    void load();
    const unlistenPlayer = subscribeSafely(subscribeYoutubePlayer, (player) => {
      setBoundName(player.boundDevice?.name ?? null);
      setDefaultName(player.defaultDevice?.name ?? null);
      setDevices(player.devices);
      setValues({
        rememberedOutputDevice: player.settings.rememberedOutputDevice,
        volume: player.settings.volume,
      });
    });
    const unlistenAudio = subscribeSafely(subscribeAudioSwitcher, () => {
      void listAudioDevices()
        .then((nextDevices) => {
          if (!cancelled) {
            setDevices(nextDevices);
          }
        })
        .catch((err: unknown) => {
          if (!cancelled) {
            setStatus(err instanceof Error ? err.message : String(err));
          }
        });
    });
    return () => {
      cancelled = true;
      unlistenPlayer();
      unlistenAudio();
    };
  }, []);

  async function save(next: Record<string, unknown>) {
    setValues(next);
    try {
      const saved = await setModuleSettings("youtube-player", next);
      setValues(saved);
      setStatus(
        "Saved. Only the YouTube player output device was updated; the Windows default playback device is unchanged.",
      );
    } catch (err) {
      setStatus(err instanceof Error ? err.message : String(err));
    }
  }

  return (
    <section className="card stack">
      <h2>YouTube Player</h2>
      <p className="muted">
        Player output: {boundName ?? "Windows default"} · Windows default: {defaultName ?? "unknown"}.
        Changing the remembered player device does not change the Windows default output.
      </p>
      <div className="field">
        <label htmlFor="youtube-remembered-device">Remembered output device</label>
        <span className="muted">
          Restored the next time the player starts, if the device is still connected.
        </span>
        <DevicePicker
          id="youtube-remembered-device"
          value={(values.rememberedOutputDevice as string | null) ?? null}
          devices={devices}
          onChange={(rememberedOutputDevice) => void save({ ...values, rememberedOutputDevice })}
        />
      </div>
      <div className="field">
        <label htmlFor="youtube-volume">Volume</label>
        <span className="muted">Player volume from 0 to 100.</span>
        <input
          id="youtube-volume"
          type="number"
          min={0}
          max={100}
          value={Number(values.volume ?? 80)}
          onChange={(event) => setValues({ ...values, volume: Number(event.target.value) })}
          onBlur={() => void save(values)}
        />
      </div>
      {devices.length === 0 ? (
        <EmptyState
          title="No playback devices"
          description="Connect an output device to remember a YouTube player route."
        />
      ) : null}
      {status ? (
        <p className={status.startsWith("Saved.") ? "muted" : "danger-text"} role="status">
          {status}
        </p>
      ) : null}
    </section>
  );
}

function AudioStudioSettingsSection() {
  const [values, setValues] = useState<Record<string, unknown>>({
    bufferDurationSeconds: 10,
    saveReplayHotkey: "Ctrl+Alt+R",
    saveReplayHotkeyEnabled: true,
    autoOpenEditorOnSave: false,
  });
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    async function load() {
      try {
        const [stored, studio] = await Promise.all([
          getModuleSettings("audio-studio"),
          getAudioStudioState(),
        ]);
        if (cancelled) {
          return;
        }
        setValues({
          bufferDurationSeconds: 10,
          saveReplayHotkey: "Ctrl+Alt+R",
          saveReplayHotkeyEnabled: true,
          autoOpenEditorOnSave: false,
          ...stored,
        });
        if (studio.shortcutError) {
          setStatus(studio.shortcutError);
        }
      } catch (err) {
        if (!cancelled) {
          setStatus(err instanceof Error ? err.message : String(err));
        }
      }
    }
    void load();
    const unlisten = subscribeSafely(subscribeAudioStudio, (studio) => {
      setValues({
        bufferDurationSeconds: studio.settings.bufferDurationSeconds,
        saveReplayHotkey: studio.settings.saveReplayHotkey,
        saveReplayHotkeyEnabled: studio.settings.saveReplayHotkeyEnabled,
        autoOpenEditorOnSave: studio.settings.autoOpenEditorOnSave,
        captureMode: studio.settings.captureMode,
        captureDeviceId: studio.settings.captureDeviceId,
        captureProcessId: studio.settings.captureProcessId,
        followDefaultDevice: studio.settings.followDefaultDevice,
      });
      if (studio.shortcutError) {
        setStatus(studio.shortcutError);
      }
    });
    return () => {
      cancelled = true;
      unlisten();
    };
  }, []);

  async function save(next: Record<string, unknown>) {
    setValues(next);
    try {
      const saved = await setModuleSettings("audio-studio", next);
      setValues(saved);
      setStatus("Saved.");
    } catch (err) {
      setStatus(err instanceof Error ? err.message : String(err));
    }
  }

  return (
    <section className="card stack">
      <h2>Audio Studio</h2>
      <div className="field">
        <label htmlFor="studio-settings-duration">Replay buffer duration (seconds)</label>
        <span className="muted">Keep between 5 seconds and 5 minutes of audio in the rolling buffer.</span>
        <input
          id="studio-settings-duration"
          type="number"
          min={5}
          max={300}
          value={Number(values.bufferDurationSeconds ?? 10)}
          onChange={(event) =>
            setValues({ ...values, bufferDurationSeconds: Number(event.target.value) })
          }
          onBlur={() => void save(values)}
        />
      </div>
      <SettingToggle
        label="Enable Save Replay hotkey"
        description="Works while the hub is minimized to the tray. Changes apply immediately."
        checked={Boolean(values.saveReplayHotkeyEnabled ?? true)}
        onChange={(saveReplayHotkeyEnabled) => void save({ ...values, saveReplayHotkeyEnabled })}
      />
      <div className="field">
        <label htmlFor="studio-settings-shortcut">Save Replay hotkey</label>
        <ShortcutRecorder
          id="studio-settings-shortcut"
          value={String(values.saveReplayHotkey ?? "Ctrl+Alt+R")}
          disabled={!Boolean(values.saveReplayHotkeyEnabled ?? true)}
          onChange={(saveReplayHotkey) => void save({ ...values, saveReplayHotkey })}
        />
      </div>
      <SettingToggle
        label="Auto-open in editor on save"
        description="Open the Clip Editor with the new recording after Save Replay."
        checked={Boolean(values.autoOpenEditorOnSave ?? false)}
        onChange={(autoOpenEditorOnSave) => void save({ ...values, autoOpenEditorOnSave })}
      />
      <div className="field">
        <label htmlFor="studio-settings-export">Default export format</label>
        <select
          id="studio-settings-export"
          value={String(values.defaultExportFormat ?? "wav")}
          onChange={(event) => void save({ ...values, defaultExportFormat: event.target.value })}
        >
          <option value="wav">WAV</option>
          <option value="ogg">OGG</option>
        </select>
      </div>
      {status ? (
        <p className={status === "Saved." ? "muted" : "danger-text"} role="status">
          {status}
        </p>
      ) : null}
    </section>
  );
}

function ModuleSettingsSection({
  module,
  schema,
}: {
  module: ModuleInfo;
  schema?: ModuleSettingsSchema;
}) {
  const [values, setValues] = useState<Record<string, unknown>>({});
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void getModuleSettings(module.id)
      .then((stored) => {
        if (cancelled) {
          return;
        }
        const defaults = Object.fromEntries(
          (schema?.fields ?? []).map((field) => [field.key, field.default]),
        );
        setValues({ ...defaults, ...stored });
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setStatus(err instanceof Error ? err.message : String(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [module.id, schema]);

  async function save(next: Record<string, unknown>) {
    setValues(next);
    try {
      const saved = await setModuleSettings(module.id, next);
      setValues(saved);
      setStatus("Saved.");
    } catch (err) {
      setStatus(err instanceof Error ? err.message : String(err));
    }
  }

  if (!schema) {
    return null;
  }

  return (
    <section className="card stack">
      <h2>{module.name}</h2>
      {schema.fields.map((field) => (
        <div className="field" key={field.key}>
          <label htmlFor={`${module.id}-${field.key}`}>{field.label}</label>
          <span className="muted">{field.description}</span>
          {field.kind === "boolean" ? (
            <Toggle
              checked={Boolean(values[field.key])}
              label={field.label}
              onChange={(checked) => void save({ ...values, [field.key]: checked })}
            />
          ) : (
            <input
              id={`${module.id}-${field.key}`}
              type={field.kind === "integer" ? "number" : "text"}
              value={values[field.key] == null ? "" : String(values[field.key])}
              onChange={(event) => {
                const raw = event.target.value;
                const nextValue =
                  field.kind === "integer" ? Number(raw) : raw.length === 0 ? null : raw;
                setValues({ ...values, [field.key]: nextValue });
              }}
              onBlur={() => void save(values)}
            />
          )}
        </div>
      ))}
      {status ? (
        <p className={status === "Saved." ? "muted" : "danger-text"} role="status">
          {status}
        </p>
      ) : null}
    </section>
  );
}
