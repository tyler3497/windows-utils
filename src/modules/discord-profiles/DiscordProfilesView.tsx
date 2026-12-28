import { useCallback, useEffect, useState } from "react";
import { ShortcutRecorder } from "../../components/ShortcutRecorder";
import { Toggle } from "../../components/Toggle";
import {
  getDiscordProfileLogs,
  getDiscordProfilesState,
  inspectDiscordAccessibility,
  probeDiscordRpc,
  setModuleSettings,
  subscribeDiscordProfiles,
  switchDiscordProfile,
  testDiscordBackgroundInteraction,
  testDiscordDetection,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
import type {
  CapabilityLabel,
  DiagnosticLogEntry,
  DiscordProfilesState,
  SupportLevel,
} from "../../types";
import type { ModuleViewProps } from "../registry";

export function DiscordProfilesView(_props: ModuleViewProps) {
  const [state, setState] = useState<DiscordProfilesState | null>(null);
  const [logs, setLogs] = useState<DiagnosticLogEntry[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [showLogs, setShowLogs] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const next = await getDiscordProfilesState();
      setState(next);
      setError(next.lastError);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
    return subscribeSafely(subscribeDiscordProfiles, (next) => {
      setState(next);
      setError(next.lastError);
    });
  }, [refresh]);

  async function run(action: () => Promise<DiscordProfilesState>) {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      setState(next);
      setError(next.lastError);
      if (showLogs) {
        setLogs(await getDiscordProfileLogs());
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      try {
        setState(await getDiscordProfilesState());
      } catch {
        // Keep the original action error if refresh also fails.
      }
      setError(message);
    } finally {
      setBusy(false);
    }
  }

  async function saveSettings(patch: Record<string, unknown>) {
    if (!state) {
      return;
    }
    const next = { ...state.settings, ...patch };
    setBusy(true);
    try {
      await setModuleSettings("discord-profiles", next);
      await refresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  const verifiedLabel = profileLabel(state?.verifiedProfile ?? null);

  return (
    <div className="stack">
      <div className="page-header">
        <h1>Discord Voice Profiles (Experimental)</h1>
        <p>
          Stage 1 proof of concept: detect Discord, inspect accessibility, and test whether Input
          Profile can be changed without disturbing the active game.
        </p>
      </div>

      {error ? (
        <div className="error-panel" role="alert">
          <p>{error}</p>
        </div>
      ) : null}
      {state?.lastMessage && state.lastMessage !== error ? (
        <div className="banner" role="status">
          {state.lastMessage}
        </div>
      ) : null}

      <section className="card stack">
        <div className="row">
          <h2>Connection Status</h2>
          <span className={`pill ${state?.detection.detected ? "ok" : "warn"}`}>
            {state?.detection.detected ? "Discord detected" : "Discord not detected"}
          </span>
        </div>
        <p className="muted">
          Processes: {state?.detection.processes.length ?? 0} · Windows:{" "}
          {state?.detection.windows.length ?? 0} · IPC pipes: {state?.detection.ipcPipes.length ?? 0}
        </p>
        {(state?.detection.processes ?? []).map((process) => (
          <div key={process.pid} className="muted">
            {process.exeName} · PID {process.pid}
            {process.imagePath ? ` · ${process.imagePath}` : ""}
          </div>
        ))}
        {(state?.detection.windows ?? []).map((window) => (
          <div key={window.hwnd} className="muted">
            HWND {window.hwnd.toString(16)} · {window.title || "(untitled)"} ·{" "}
            {window.visible ? "visible" : "hidden"}
            {window.minimized ? " · minimized" : ""}
            {window.foreground ? " · foreground" : ""}
          </div>
        ))}
        <p>
          Automation backend: <strong>{state?.backend.label ?? "Unknown"}</strong>{" "}
          <SupportPill level={state?.backend.supportLevel ?? "experimental"} />
        </p>
        <p className="muted">{state?.backend.notes}</p>
        <p>
          Profile verification:{" "}
          {state?.profileVerificationAvailable ? "selection state readable" : "unavailable"}
        </p>
      </section>

      <section className="card stack">
        <div className="row">
          <h2>Profile Controls</h2>
          <SupportPill level={state?.switchingSupported ? "experimental" : "unsupported"} />
        </div>
        <p>
          Current detected profile:{" "}
          <strong>{verifiedLabel ?? "Not verified"}</strong>
        </p>
        <p className="muted">
          A profile is shown as active only after accessibility selection state confirms it. Stage 1
          does not claim a switch from sending a command.
        </p>
        <div className="row" style={{ justifyContent: "flex-start" }}>
          <button
            className="btn primary"
            type="button"
            disabled={busy}
            onClick={() => void run(() => switchDiscordProfile("voiceIsolation"))}
          >
            Switch to Voice Isolation
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(() => switchDiscordProfile("studio"))}
          >
            Switch to Studio
          </button>
        </div>
        <p className="muted">
          Switching stays gated until a signed-in Discord client confirms a method that does not
          change the foreground window or keyboard focus.
        </p>
      </section>

      <section className="card stack">
        <h2>Hotkey Configuration</h2>
        <div className="row">
          <div>
            <strong>Enable global hotkeys</strong>
            <div className="muted">Uses RegisterHotKey. No synthetic keyboard or mouse input.</div>
          </div>
          <Toggle
            checked={Boolean(state?.settings.hotkeysEnabled ?? true)}
            label="Enable global hotkeys"
            onChange={(hotkeysEnabled) => void saveSettings({ hotkeysEnabled })}
          />
        </div>
        <div className="field">
          <label htmlFor="discord-voice-isolation-hotkey">Voice Isolation shortcut</label>
          <ShortcutRecorder
            id="discord-voice-isolation-hotkey"
            value={state?.settings.voiceIsolationHotkey ?? "Ctrl+Alt+F9"}
            disabled={!state?.settings.hotkeysEnabled || busy}
            onChange={(voiceIsolationHotkey) => void saveSettings({ voiceIsolationHotkey })}
          />
          <HotkeyStatusLine
            registered={state?.hotkeys.voiceIsolation.registered ?? false}
            error={state?.hotkeys.voiceIsolation.error ?? null}
          />
        </div>
        <div className="field">
          <label htmlFor="discord-studio-hotkey">Studio shortcut</label>
          <ShortcutRecorder
            id="discord-studio-hotkey"
            value={state?.settings.studioHotkey ?? "Ctrl+Alt+F10"}
            disabled={!state?.settings.hotkeysEnabled || busy}
            onChange={(studioHotkey) => void saveSettings({ studioHotkey })}
          />
          <HotkeyStatusLine
            registered={state?.hotkeys.studio.registered ?? false}
            error={state?.hotkeys.studio.error ?? null}
          />
        </div>
      </section>

      <section className="card stack">
        <h2>Testing and Diagnostics</h2>
        <div className="row" style={{ justifyContent: "flex-start", flexWrap: "wrap" }}>
          <button className="btn" type="button" disabled={busy} onClick={() => void run(testDiscordDetection)}>
            Test Discord detection
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(inspectDiscordAccessibility)}
          >
            Inspect Discord accessibility tree
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(testDiscordBackgroundInteraction)}
          >
            Test background accessibility interaction
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(() => switchDiscordProfile("voiceIsolation"))}
          >
            Test profile switching
          </button>
          <button className="btn" type="button" disabled={busy} onClick={() => void run(probeDiscordRpc)}>
            Probe Discord RPC
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => {
              setShowLogs(true);
              void getDiscordProfileLogs()
                .then(setLogs)
                .catch((err: unknown) => {
                  setError(err instanceof Error ? err.message : String(err));
                });
            }}
          >
            View diagnostic logs
          </button>
        </div>

        {state?.lastInspection ? (
          <div className="stack">
            <h3>Last accessibility inspection</h3>
            <p className="muted">
              Elements: {state.lastInspection.elementsDiscovered} · Voice Isolation:{" "}
              {yesNo(state.lastInspection.voiceIsolationFound)} · Studio:{" "}
              {yesNo(state.lastInspection.studioFound)} · Input Profile:{" "}
              {yesNo(state.lastInspection.inputProfileFound)}
            </p>
            {state.lastInspection.notes.map((note) => (
              <p key={note} className="muted">
                {note}
              </p>
            ))}
            <div className="diag-tree">
              {state.lastInspection.elements.slice(0, 80).map((element, index) => (
                <div key={`${element.name}-${index}`} className="diag-tree-row">
                  {"· ".repeat(element.depth)}
                  {element.controlType} {element.name || "(unnamed)"}
                  {element.invokePattern ? " · Invoke" : ""}
                  {element.selectionItemPattern ? " · SelectionItem" : ""}
                  {element.togglePattern ? " · Toggle" : ""}
                  {element.isSelected === true ? " · selected" : ""}
                </div>
              ))}
            </div>
          </div>
        ) : null}

        {state?.rpcProbe ? (
          <div className="stack">
            <h3>Last RPC probe</h3>
            <p className="muted">
              Pipes: {state.rpcProbe.pipesFound.join(", ") || "none"} · Handshake:{" "}
              {yesNo(state.rpcProbe.handshakeOk)} · Input Profile field:{" "}
              {yesNo(state.rpcProbe.inputProfileFieldPresent)}
            </p>
            {state.rpcProbe.error ? <p className="danger-text">{state.rpcProbe.error}</p> : null}
          </div>
        ) : null}

        {showLogs ? (
          <div className="stack">
            <h3>Diagnostic logs</h3>
            {logs.length === 0 ? <p className="muted">No diagnostic entries yet.</p> : null}
            {logs
              .slice()
              .reverse()
              .map((entry) => (
                <article key={`${entry.timestamp}-${entry.operation}`} className="diag-log">
                  <strong>
                    {entry.timestamp} · {entry.operation}
                  </strong>
                  <div className="muted">
                    Hotkey: {entry.triggeredHotkey ?? "none"} · Requested:{" "}
                    {profileLabel(entry.requestedProfile) ?? "none"} · Backend: {entry.backend ?? "none"}
                  </div>
                  <div className="muted">
                    Verification: {entry.verificationSucceeded ? "succeeded" : "not verified"}
                    {entry.error ? ` · ${entry.error}` : ""}
                  </div>
                  {entry.actions.map((action) => (
                    <div key={action}>{action}</div>
                  ))}
                </article>
              ))}
          </div>
        ) : null}
      </section>

      <section className="card stack">
        <h2>Capability classification</h2>
        {(state?.capabilities ?? []).map((capability) => (
          <CapabilityRow key={capability.name} capability={capability} />
        ))}
      </section>
    </div>
  );
}

function SupportPill({ level }: { level: SupportLevel }) {
  const label =
    level === "supported" ? "Supported" : level === "experimental" ? "Experimental" : "Unsupported";
  return <span className={`pill ${level === "supported" ? "ok" : level === "unsupported" ? "warn" : ""}`}>{label}</span>;
}

function CapabilityRow({ capability }: { capability: CapabilityLabel }) {
  return (
    <div className="row">
      <div>
        <strong>{capability.name}</strong>
        <div className="muted">{capability.detail}</div>
      </div>
      <SupportPill level={capability.level} />
    </div>
  );
}

function HotkeyStatusLine({ registered, error }: { registered: boolean; error: string | null }) {
  if (error) {
    return <span className="danger-text">{error}</span>;
  }
  return <span className="muted">{registered ? "Registered" : "Not registered"}</span>;
}

function profileLabel(profile: DiscordProfilesState["verifiedProfile"]): string | null {
  if (profile === "voiceIsolation") return "Voice Isolation";
  if (profile === "studio") return "Studio";
  return null;
}

function yesNo(value: boolean): string {
  return value ? "yes" : "no";
}
