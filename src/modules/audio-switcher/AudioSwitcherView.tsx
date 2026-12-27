import { useCallback, useEffect, useState } from "react";
import {
  getAudioSwitcherState,
  selectAudioDevice,
  subscribeAudioSwitcher,
  toggleAudioOutput,
} from "../../lib/ipc";
import type { AudioSwitcherState, DeviceSlot } from "../../types";
import type { ModuleViewProps } from "../registry";

export function AudioSwitcherView(_props: ModuleViewProps) {
  const [state, setState] = useState<AudioSwitcherState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const next = await getAudioSwitcherState();
      setState(next);
      setError(next.lastError ?? next.shortcutError);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
    let unlisten: (() => void) | undefined;
    void subscribeAudioSwitcher(() => {
      void refresh();
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, [refresh]);

  async function run(action: () => Promise<AudioSwitcherState>) {
    setBusy(true);
    setError(null);
    setNotice(null);
    const previousId = state?.currentDevice?.id ?? null;
    try {
      const next = await action();
      setState(next);
      setError(next.lastError ?? next.shortcutError);
      if (
        previousId &&
        next.currentDevice?.id === previousId &&
        next.settings.fallbackDevice === previousId
      ) {
        setNotice("Already using the fallback device because neither Device A nor Device B is active.");
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      await refresh();
    } finally {
      setBusy(false);
    }
  }

  const currentName = state?.currentDevice?.name ?? "No default playback device";

  return (
    <div className="stack">
      <div className="page-header">
        <h1>Audio Switcher</h1>
        <p>Toggle the default playback device between two outputs.</p>
      </div>

      <section className="card switch-hero">
        <div>
          <div className="muted">Current Windows output</div>
          <h2>{currentName}</h2>
          <p className="muted">
            Shortcut:{" "}
            {state?.settings.shortcutEnabled
              ? state.settings.globalShortcut
              : "disabled"}
            {state?.shortcutRegistered ? " · registered" : ""}
          </p>
        </div>
        <button
          className="btn primary switch-button"
          type="button"
          disabled={busy}
          onClick={() => void run(() => toggleAudioOutput())}
        >
          Switch
        </button>
      </section>

      {error ? <div className="error-panel">{error}</div> : null}
      {notice ? (
        <div className="banner" role="status">
          {notice}
        </div>
      ) : null}

      <div className="card-grid">
        <DeviceCard
          title="Device A"
          slot={state?.deviceA}
          onSelect={(id) => void run(() => selectAudioDevice(id))}
        />
        <DeviceCard
          title="Device B"
          slot={state?.deviceB}
          onSelect={(id) => void run(() => selectAudioDevice(id))}
        />
        <DeviceCard
          title="Fallback"
          slot={state?.fallback}
          onSelect={(id) => void run(() => selectAudioDevice(id))}
        />
      </div>

      <section className="card stack">
        <h2>All playback devices</h2>
        <p className="muted">Select any active output.</p>
        <div className="device-list">
          {(state?.devices ?? []).map((device) => (
            <button
              key={device.id}
              className={`device-row ${device.isDefault ? "active" : ""}`}
              type="button"
              onClick={() => void run(() => selectAudioDevice(device.id))}
            >
              <span>{device.name}</span>
              <span className={`pill ${device.isDefault ? "ok" : ""}`}>
                {device.isDefault ? "Active" : "Available"}
              </span>
            </button>
          ))}
          {state && state.devices.length === 0 ? (
            <p className="muted">No active playback devices were found.</p>
          ) : null}
        </div>
      </section>
    </div>
  );
}

function DeviceCard({
  title,
  slot,
  onSelect,
}: {
  title: string;
  slot?: DeviceSlot;
  onSelect: (deviceId: string) => void;
}) {
  const configured = Boolean(slot?.configuredId);
  const status = !configured
    ? "Not configured"
    : slot?.isDefault
      ? "Active"
      : slot?.available
        ? "Available"
        : "Disconnected";

  return (
    <section className="card stack">
      <div className="row">
        <h2>{title}</h2>
        <span className={`pill ${slot?.isDefault ? "ok" : slot?.available ? "" : "warn"}`}>
          {status}
        </span>
      </div>
      <p>{slot?.name ?? "Choose this device in Settings."}</p>
      <div>
        <button
          className="btn"
          type="button"
          disabled={!slot?.configuredId || !slot.available}
          onClick={() => slot?.configuredId && onSelect(slot.configuredId)}
        >
          Use this device
        </button>
      </div>
    </section>
  );
}
