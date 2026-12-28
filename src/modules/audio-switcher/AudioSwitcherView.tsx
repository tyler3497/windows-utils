import { useCallback, useEffect, useState } from "react";
import { EmptyState } from "../../components/EmptyState";
import {
  getAudioSwitcherState,
  selectAudioDevice,
  subscribeAudioSwitcher,
  toggleAudioOutput,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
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
    return subscribeSafely(subscribeAudioSwitcher, () => {
      void refresh();
    });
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
      const message = err instanceof Error ? err.message : String(err);
      try {
        setState(await getAudioSwitcherState());
      } catch {
        // Keep the original action error if the refresh also fails.
      }
      setError(message);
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
          title="Switch between Device A and Device B"
          onClick={() => void run(() => toggleAudioOutput())}
        >
          Switch
        </button>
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
            <EmptyState
              title="No active playback devices"
              description="Connect speakers, headphones, or a DAC. This list refreshes when Windows reports a device change."
              actionLabel="Refresh devices"
              onAction={() => void refresh()}
            />
          ) : null}
          {!state && !error ? <p className="muted">Loading playback devices…</p> : null}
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
