import { useEffect, useState } from "react";
import { Toggle } from "../components/Toggle";
import { getModuleSettings, setModuleSettings } from "../lib/ipc";
import type {
  AppSettings,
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
          description="Stored now. The Windows startup registration is applied in a later phase."
          checked={draft.launchAtStartup}
          onChange={(launchAtStartup) => void persist({ ...draft, launchAtStartup })}
        />
        <SettingToggle
          label="Minimize to tray"
          description="Stored now. The tray icon and close-to-tray behavior land after the shell is complete."
          checked={draft.minimizeToTray}
          onChange={(minimizeToTray) => void persist({ ...draft, minimizeToTray })}
        />
        <SettingToggle
          label="Start minimized"
          description="When enabled, the hub will open minimized once window lifetime handling is added."
          checked={draft.startMinimized}
          onChange={(startMinimized) => void persist({ ...draft, startMinimized })}
        />
      </section>

      <section className="card stack">
        <h2>Updates</h2>
        <SettingToggle
          label="Check for updates on startup"
          description="The GitHub Releases updater is scheduled for Phase 4."
          checked={draft.updates.checkOnStartup}
          onChange={(checkOnStartup) =>
            void persist({ ...draft, updates: { ...draft.updates, checkOnStartup } })
          }
        />
        <SettingToggle
          label="Download updates automatically"
          description="Kept off by default until signed releases are published."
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
        </div>
      </section>

      {modules.map((module) => (
        <ModuleSettingsSection
          key={module.id}
          module={module}
          schema={schemas[module.id]}
        />
      ))}

      <p className="muted">{saving ? "Saving…" : message}</p>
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
    void getModuleSettings(module.id).then((stored) => {
      const defaults = Object.fromEntries(
        (schema?.fields ?? []).map((field) => [field.key, field.default]),
      );
      setValues({ ...defaults, ...stored });
    });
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
      {status ? <p className="muted">{status}</p> : null}
    </section>
  );
}
