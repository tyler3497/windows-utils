import { useCallback, useEffect, useMemo, useState } from "react";
import { AppWindow, Square } from "lucide-react";
import { EmptyState } from "../../components/EmptyState";
import { ShortcutRecorder } from "../../components/ShortcutRecorder";
import { Toggle } from "../../components/Toggle";
import { MAX_SOUNDBOARD_VOLUME } from "../../lib/audioMath";
import {
  createSoundboardButton,
  createSoundboardPage,
  deleteSoundboardButton,
  deleteSoundboardPage,
  getSoundboardState,
  pauseSoundboardButton,
  playSoundboardButton,
  renameSoundboardPage,
  restartSoundboardButton,
  resumeSoundboardButton,
  setSoundboardButtonLoop,
  stopAllSoundboard,
  stopSoundboardButton,
  subscribeSoundboard,
  subscribeSoundboardPlayback,
  updateSoundboardButton,
  updateSoundboardSettings,
  openCompactSoundboard,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
import type {
  SoundboardButton,
  SoundboardButtonDraft,
  SoundboardOverlapMode,
  SoundboardState,
} from "../../types";
import { SOUNDBOARD_COLORS } from "../../types";
import { SoundboardTransport, soundboardButtonSubtitle } from "./SoundboardTransport";

const OVERLAP_OPTIONS: { id: SoundboardOverlapMode; label: string }[] = [
  { id: "allowOverlap", label: "Allow Overlap" },
  { id: "stopPrevious", label: "Stop Previous" },
  { id: "preventDuplicate", label: "Prevent Duplicate" },
];

export function Soundboard() {
  const [state, setState] = useState<SoundboardState | null>(null);
  const [pageId, setPageId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState<SoundboardButton | "new" | null>(null);
  const [pageName, setPageName] = useState("");
  const [renaming, setRenaming] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const next = await getSoundboardState();
      setState(next);
      setError(next.lastError);
      if (next.lastNotice) {
        setNotice(next.lastNotice);
      }
      setPageId((current) => current ?? next.pages[0]?.id ?? null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
    const unlistenState = subscribeSafely(subscribeSoundboard, (next) => {
      setState(next);
      setError(next.lastError);
      if (next.lastNotice) {
        setNotice(next.lastNotice);
      }
    });
    const unlistenPlayback = subscribeSafely(subscribeSoundboardPlayback, (playback) => {
      setState((current) => (current ? { ...current, playback } : current));
    });
    return () => {
      unlistenState();
      unlistenPlayback();
    };
  }, [refresh]);

  async function run(action: () => Promise<SoundboardState>) {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      setState(next);
      setNotice(next.lastNotice);
      setError(next.lastError);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  const pages = state?.pages ?? [];
  const activePage = pages.find((page) => page.id === pageId) ?? pages[0] ?? null;
  const settings = state?.settings;
  const buttons = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return (state?.buttons ?? [])
      .filter((button) => !activePage || button.pageId === activePage.id)
      .filter((button) => {
        if (!needle) {
          return true;
        }
        return (
          button.name.toLowerCase().includes(needle) ||
          (button.clipName ?? "").toLowerCase().includes(needle) ||
          (button.hotkey ?? "").toLowerCase().includes(needle)
        );
      })
      .sort((left, right) => left.sortOrder - right.sortOrder);
  }, [state?.buttons, activePage, query]);

  function voicesFor(buttonId: string) {
    return (state?.playback.voices ?? []).filter((voice) => voice.buttonId === buttonId);
  }

  return (
    <div className="stack">
      <section className="card stack">
        <div className="row" style={{ flexWrap: "wrap", gap: 12 }}>
          <h2>Soundboard</h2>
          <button
            className="btn primary"
            type="button"
            disabled={busy}
            title="Stop every playing sound"
            onClick={() => void run(() => stopAllSoundboard())}
          >
            <Square size={14} />
            Stop All
          </button>
          <button
            className="btn"
            type="button"
            title="Open an always-on-top compact soundboard"
            onClick={() =>
              void openCompactSoundboard().catch((err: unknown) =>
                setError(err instanceof Error ? err.message : String(err)),
              )
            }
          >
            <AppWindow size={14} />
            Open compact window
          </button>
        </div>
        <p className="muted">
          Trigger clips from this board or a global hotkey. Playback keeps running while the window
          is minimized and never changes the Windows default output device.
        </p>
        <div className="soundboard-toolbar">
          <div className="field">
            <label htmlFor="soundboard-master">
              Master volume ({Math.round((settings?.masterVolume ?? 1) * 100)}%)
            </label>
            <input
              id="soundboard-master"
              type="range"
              min={0}
              max={MAX_SOUNDBOARD_VOLUME}
              step={0.01}
              value={settings?.masterVolume ?? 1}
              disabled={!settings || busy}
              onChange={(event) => {
                const masterVolume = Number(event.target.value);
                setState((current) =>
                  current
                    ? { ...current, settings: { ...current.settings, masterVolume } }
                    : current,
                );
              }}
              onMouseUp={(event) => {
                if (!settings) {
                  return;
                }
                const masterVolume = Number((event.target as HTMLInputElement).value);
                void run(() => updateSoundboardSettings({ ...settings, masterVolume }));
              }}
            />
          </div>
          <div className="field">
            <label htmlFor="soundboard-overlap">Overlap mode</label>
            <select
              id="soundboard-overlap"
              value={settings?.overlapMode ?? "allowOverlap"}
              disabled={!settings || busy}
              onChange={(event) => {
                if (!settings) {
                  return;
                }
                void run(() =>
                  updateSoundboardSettings({
                    ...settings,
                    overlapMode: event.target.value as SoundboardOverlapMode,
                  }),
                );
              }}
            >
              {OVERLAP_OPTIONS.map((option) => (
                <option key={option.id} value={option.id}>
                  {option.label}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="soundboard-device">Output device</label>
            <select
              id="soundboard-device"
              value={settings?.outputDeviceId ?? ""}
              disabled={!settings || busy}
              onChange={(event) => {
                if (!settings) {
                  return;
                }
                void run(() =>
                  updateSoundboardSettings({
                    ...settings,
                    outputDeviceId: event.target.value || null,
                  }),
                );
              }}
            >
              <option value="">Default playback device</option>
              {(state?.renderDevices ?? []).map((device) => (
                <option key={device.id} value={device.id}>
                  {device.name}
                  {device.isDefault ? " (default)" : ""}
                </option>
              ))}
            </select>
          </div>
        </div>
        <div className="soundboard-toolbar">
          <div className="row">
            <div>
              <strong>Hear clips myself</strong>
              <div className="muted">
                Play the soundboard to a second output so you can monitor it locally.
              </div>
            </div>
            <Toggle
              checked={settings?.monitorEnabled ?? false}
              label="Enable soundboard monitor output"
              onChange={(monitorEnabled) => {
                if (!settings) {
                  return;
                }
                void run(() => updateSoundboardSettings({ ...settings, monitorEnabled }));
              }}
            />
          </div>
          <div className="field">
            <label htmlFor="soundboard-monitor-device">Monitor output device</label>
            <select
              id="soundboard-monitor-device"
              value={settings?.monitorDeviceId ?? ""}
              disabled={!settings || busy}
              onChange={(event) => {
                if (!settings) {
                  return;
                }
                void run(() =>
                  updateSoundboardSettings({
                    ...settings,
                    monitorDeviceId: event.target.value || null,
                  }),
                );
              }}
            >
              <option value="">Default playback device</option>
              {(state?.renderDevices ?? []).map((device) => (
                <option key={device.id} value={device.id}>
                  {device.name}
                  {device.isDefault ? " (default)" : ""}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="soundboard-monitor-volume">
              Monitor volume ({Math.round((settings?.monitorVolume ?? 1) * 100)}%)
            </label>
            <input
              id="soundboard-monitor-volume"
              type="range"
              min={0}
              max={MAX_SOUNDBOARD_VOLUME}
              step={0.01}
              value={settings?.monitorVolume ?? 1}
              disabled={!settings || busy}
              onChange={(event) => {
                const monitorVolume = Number(event.target.value);
                setState((current) =>
                  current
                    ? { ...current, settings: { ...current.settings, monitorVolume } }
                    : current,
                );
              }}
              onMouseUp={(event) => {
                if (!settings) {
                  return;
                }
                const monitorVolume = Number((event.target as HTMLInputElement).value);
                void run(() => updateSoundboardSettings({ ...settings, monitorVolume }));
              }}
            />
          </div>
        </div>
        {state?.monitorStatusMessage ? (
          <p className={state.monitorStatus === "playing" ? "muted" : "danger-text"}>
            {state.monitorStatusMessage}
          </p>
        ) : null}
        <div className="field">
          <label htmlFor="soundboard-monitor-hotkey">Monitor on/off hotkey</label>
          <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
            <ShortcutRecorder
              id="soundboard-monitor-hotkey"
              value={settings?.monitorHotkey ?? ""}
              disabled={!settings || busy}
              onChange={(monitorHotkey) => {
                if (!settings) {
                  return;
                }
                void run(() => updateSoundboardSettings({ ...settings, monitorHotkey }));
              }}
            />
            <button
              className="btn"
              type="button"
              disabled={!settings?.monitorHotkey || busy}
              onClick={() => {
                if (!settings) {
                  return;
                }
                void run(() => updateSoundboardSettings({ ...settings, monitorHotkey: null }));
              }}
            >
              Clear
            </button>
          </div>
          {state?.monitorHotkeyError ? (
            <p className="danger-text">{state.monitorHotkeyError}</p>
          ) : null}
        </div>
        <div className="field">
          <label htmlFor="soundboard-stop-all">Stop All hotkey</label>
          <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
            <ShortcutRecorder
              id="soundboard-stop-all"
              value={settings?.stopAllHotkey ?? ""}
              disabled={!settings || busy}
              onChange={(stopAllHotkey) => {
                if (!settings) {
                  return;
                }
                void run(() => updateSoundboardSettings({ ...settings, stopAllHotkey }));
              }}
            />
            <button
              className="btn"
              type="button"
              disabled={!settings?.stopAllHotkey || busy}
              onClick={() => {
                if (!settings) {
                  return;
                }
                void run(() => updateSoundboardSettings({ ...settings, stopAllHotkey: null }));
              }}
            >
              Clear
            </button>
          </div>
          {state?.stopAllHotkeyError ? (
            <p className="danger-text">{state.stopAllHotkeyError}</p>
          ) : null}
        </div>
      </section>

      {error ? (
        <div className="error-panel" role="alert">
          {error}
        </div>
      ) : null}
      {notice ? (
        <div className="banner" role="status">
          {notice}
        </div>
      ) : null}

      <section className="card stack">
        <div className="row" style={{ flexWrap: "wrap", gap: 8 }}>
          <div className="mode-pills">
            {pages.map((page) => (
              <button
                key={page.id}
                className={`btn ${activePage?.id === page.id ? "primary" : ""}`}
                type="button"
                onClick={() => setPageId(page.id)}
              >
                {page.name}
              </button>
            ))}
          </div>
          <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
            <input
              value={pageName}
              onChange={(event) => setPageName(event.target.value)}
              placeholder="New page name"
            />
            <button
              className="btn"
              type="button"
              disabled={!pageName.trim() || busy}
              onClick={() =>
                void run(async () => {
                  const next = await createSoundboardPage(pageName.trim());
                  setPageName("");
                  setPageId(next.pages[next.pages.length - 1]?.id ?? pageId);
                  return next;
                })
              }
            >
              Add page
            </button>
            <button
              className="btn"
              type="button"
              disabled={!activePage || busy}
              onClick={() => setRenaming((value) => !value)}
            >
              Rename
            </button>
            <button
              className="btn"
              type="button"
              disabled={!activePage || pages.length <= 1 || busy}
              onClick={() => {
                if (!activePage) {
                  return;
                }
                void run(async () => {
                  const next = await deleteSoundboardPage(activePage.id);
                  setPageId(next.pages[0]?.id ?? null);
                  return next;
                });
              }}
            >
              Delete page
            </button>
          </div>
        </div>
        {renaming && activePage ? (
          <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
            <input
              defaultValue={activePage.name}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  const name = (event.target as HTMLInputElement).value;
                  void run(() => renameSoundboardPage(activePage.id, name));
                  setRenaming(false);
                }
              }}
            />
            <span className="muted">Press Enter to save the new page name.</span>
          </div>
        ) : null}
        <div className="field">
          <label htmlFor="soundboard-search">Search buttons</label>
          <input
            id="soundboard-search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Name, clip, or hotkey"
          />
        </div>
        <div className="row">
          <h2>{activePage?.name ?? "Buttons"}</h2>
          <button
            className="btn primary"
            type="button"
            disabled={!activePage || busy}
            onClick={() => setEditing("new")}
          >
            Add button
          </button>
        </div>
        {buttons.length === 0 ? (
          <EmptyState
            title="No buttons on this page"
            description="Add a button and link it to a clip from the library. Missing clip files stay on the board with a warning."
          />
        ) : (
          <div className="soundboard-grid">
            {buttons.map((button) => {
              const voices = voicesFor(button.id);
              const playing = voices.some((voice) => voice.status === "playing");
              const paused = voices.some((voice) => voice.status === "paused");
              return (
                <article
                  key={button.id}
                  className={`soundboard-button ${playing ? "playing" : ""} ${paused ? "paused" : ""} ${
                    button.missing ? "missing" : ""
                  }`}
                  style={{ borderColor: button.color }}
                >
                  <button
                    className="soundboard-trigger"
                    type="button"
                    disabled={busy || button.missing}
                    title={button.missing ? "Clip file is missing" : `Play ${button.name}`}
                    onClick={() => void run(() => playSoundboardButton(button.id))}
                  >
                    <span className="soundboard-swatch" style={{ background: button.color }} />
                    <strong>
                      {button.icon ? `${button.icon} ` : ""}
                      {button.name}
                    </strong>
                    <span className="muted">
                      {soundboardButtonSubtitle(button, { includeHotkeyAndVolume: true })}
                    </span>
                  </button>
                  {button.missing ? <span className="pill warn">Missing clip</span> : null}
                  {playing ? <span className="pill ok">Playing</span> : null}
                  {paused ? <span className="pill">Paused</span> : null}
                  {button.hotkeyError ? <p className="danger-text">{button.hotkeyError}</p> : null}
                  <SoundboardTransport
                    voices={voices}
                    looping={button.loopEnabled}
                    disabled={busy || button.missing}
                    onPause={() => void run(() => pauseSoundboardButton(button.id))}
                    onResume={() => void run(() => resumeSoundboardButton(button.id))}
                    onRestart={() => void run(() => restartSoundboardButton(button.id))}
                    onStop={() => void run(() => stopSoundboardButton(button.id))}
                    onToggleLoop={() =>
                      void run(() => setSoundboardButtonLoop(button.id, !button.loopEnabled))
                    }
                  />
                  <button className="btn" type="button" onClick={() => setEditing(button)}>
                    Edit
                  </button>
                </article>
              );
            })}
          </div>
        )}
      </section>

      {editing ? (
        <ButtonEditor
          button={editing === "new" ? null : editing}
          pageId={activePage?.id ?? ""}
          clips={state?.clips ?? []}
          busy={busy}
          onClose={() => setEditing(null)}
          onSave={(draft) =>
            void run(async () => {
              const next =
                editing === "new"
                  ? await createSoundboardButton(draft)
                  : await updateSoundboardButton(editing.id, draft);
              setEditing(null);
              return next;
            })
          }
          onDelete={
            editing === "new"
              ? undefined
              : () =>
                  void run(async () => {
                    const next = await deleteSoundboardButton(editing.id);
                    setEditing(null);
                    return next;
                  })
          }
        />
      ) : null}
    </div>
  );
}

function ButtonEditor({
  button,
  pageId,
  clips,
  busy,
  onClose,
  onSave,
  onDelete,
}: {
  button: SoundboardButton | null;
  pageId: string;
  clips: SoundboardState["clips"];
  busy: boolean;
  onClose: () => void;
  onSave: (draft: SoundboardButtonDraft) => void;
  onDelete?: () => void;
}) {
  const [name, setName] = useState(button?.name ?? "");
  const [color, setColor] = useState(button?.color ?? SOUNDBOARD_COLORS[0]);
  const [icon, setIcon] = useState(button?.icon ?? "");
  const [clipId, setClipId] = useState(button?.clipId ?? clips[0]?.id ?? "");
  const [hotkey, setHotkey] = useState(button?.hotkey ?? "");
  const [volume, setVolume] = useState(button?.volume ?? 1);
  const [loopEnabled, setLoopEnabled] = useState(button?.loopEnabled ?? false);
  const [overlapMode, setOverlapMode] = useState(button?.overlapMode ?? "");

  return (
    <section className="card stack">
      <div className="row">
        <h2>{button ? "Edit button" : "Add button"}</h2>
        <button className="btn" type="button" onClick={onClose}>
          Close
        </button>
      </div>
      <div className="field">
        <label htmlFor="button-name">Display name</label>
        <input id="button-name" value={name} onChange={(event) => setName(event.target.value)} />
      </div>
      <div className="field">
        <label>Color</label>
        <div className="soundboard-colors">
          {SOUNDBOARD_COLORS.map((swatch) => (
            <button
              key={swatch}
              className={`soundboard-color ${color === swatch ? "active" : ""}`}
              type="button"
              style={{ background: swatch }}
              aria-label={`Use color ${swatch}`}
              onClick={() => setColor(swatch)}
            />
          ))}
        </div>
      </div>
      <div className="field">
        <label htmlFor="button-icon">Icon (optional)</label>
        <input
          id="button-icon"
          value={icon}
          onChange={(event) => setIcon(event.target.value)}
          placeholder="Emoji or short label"
        />
      </div>
      <div className="field">
        <label htmlFor="button-clip">Linked clip</label>
        <select id="button-clip" value={clipId} onChange={(event) => setClipId(event.target.value)}>
          <option value="">Choose a clip</option>
          {clips.map((clip) => (
            <option key={clip.id} value={clip.id}>
              {clip.name}
              {clip.missing ? " (missing)" : ""}
            </option>
          ))}
        </select>
      </div>
      <div className="field">
        <label htmlFor="button-hotkey">Global hotkey</label>
        <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
          <ShortcutRecorder id="button-hotkey" value={hotkey} onChange={setHotkey} />
          <button className="btn" type="button" onClick={() => setHotkey("")}>
            Clear
          </button>
        </div>
        {button?.hotkeyError ? <p className="danger-text">{button.hotkeyError}</p> : null}
      </div>
      <div className="field">
        <label htmlFor="button-volume">Button volume ({Math.round(volume * 100)}%)</label>
        <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
          <input
            id="button-volume"
            type="range"
            min={0}
            max={MAX_SOUNDBOARD_VOLUME}
            step={0.01}
            value={volume}
            onChange={(event) => setVolume(Number(event.target.value))}
          />
          <input
            aria-label="Button volume percent"
            type="number"
            min={0}
            max={500}
            step={1}
            value={Math.round(volume * 100)}
            onChange={(event) =>
              setVolume(Math.min(MAX_SOUNDBOARD_VOLUME, Math.max(0, Number(event.target.value) / 100)))
            }
          />
        </div>
        {volume > 1 ? (
          <p className="muted">Volumes above 100% are limited by the soundboard soft clipper.</p>
        ) : null}
      </div>
      <div className="row">
        <div>
          <strong>Loop</strong>
          <div className="muted">Restart this clip when it reaches the end.</div>
        </div>
        <Toggle checked={loopEnabled} label="Loop button" onChange={setLoopEnabled} />
      </div>
      <div className="field">
        <label htmlFor="button-overlap">Overlap override</label>
        <select
          id="button-overlap"
          value={overlapMode}
          onChange={(event) => setOverlapMode(event.target.value)}
        >
          <option value="">Use soundboard default</option>
          {OVERLAP_OPTIONS.map((option) => (
            <option key={option.id} value={option.id}>
              {option.label}
            </option>
          ))}
        </select>
      </div>
      <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
        <button
          className="btn primary"
          type="button"
          disabled={busy || !clipId}
          onClick={() =>
            onSave({
              pageId,
              name,
              color,
              icon: icon || null,
              clipId,
              hotkey: hotkey || null,
              volume,
              loopEnabled,
              overlapMode: overlapMode || null,
            })
          }
        >
          Save button
        </button>
        {onDelete ? (
          <button className="btn" type="button" disabled={busy} onClick={onDelete}>
            Delete button
          </button>
        ) : null}
      </div>
    </section>
  );
}
