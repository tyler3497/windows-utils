import { useCallback, useEffect, useState } from "react";
import { Toggle } from "../../components/Toggle";
import {
  getAudioVirtualMicState,
  reconnectAudioVirtualMic,
  refreshAudioVirtualMicDevices,
  subscribeAudioVirtualMic,
  subscribeAudioVirtualMicMeter,
  subscribeAudioVirtualMicStatus,
  updateAudioVirtualMicSettings,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
import type {
  AudioMixerChannelMeter,
  AudioVirtualMicState,
  VirtualMicSampleRate,
  VirtualMicSettings,
} from "../../types";
import { DEFAULT_VIRTUAL_MIC_SETTINGS, EMPTY_VIRTUAL_MIC_METER } from "../../types";

const SAMPLE_RATES: { id: VirtualMicSampleRate; label: string }[] = [
  { id: "matchDevice", label: "Match Device" },
  { id: "hz44100", label: "44.1 kHz" },
  { id: "hz48000", label: "48 kHz" },
];

export function VirtualMicrophone() {
  const [state, setState] = useState<AudioVirtualMicState | null>(null);
  const [meter, setMeter] = useState<AudioMixerChannelMeter>(EMPTY_VIRTUAL_MIC_METER);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const next = await getAudioVirtualMicState();
      setState(next);
      setMeter(next.meter);
      setError(next.lastError);
      if (next.lastNotice) {
        setNotice(next.lastNotice);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
    const unlistenState = subscribeSafely(subscribeAudioVirtualMic, (next) => {
      setState(next);
      setMeter(next.meter);
      setError(next.lastError);
      if (next.lastNotice) {
        setNotice(next.lastNotice);
      }
    });
    const unlistenMeter = subscribeSafely(subscribeAudioVirtualMicMeter, (next) => {
      setMeter(next);
    });
    const unlistenStatus = subscribeSafely(subscribeAudioVirtualMicStatus, (status) => {
      setState((current) => (current ? { ...current, status } : current));
    });
    return () => {
      unlistenState();
      unlistenMeter();
      unlistenStatus();
    };
  }, [refresh]);

  async function run(action: () => Promise<AudioVirtualMicState>) {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      setState(next);
      setMeter(next.meter);
      setError(next.lastError);
      setNotice(next.lastNotice);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      try {
        const next = await getAudioVirtualMicState();
        setState(next);
        setMeter(next.meter);
      } catch {
        // Keep the original action error if the refresh also fails.
      }
      setError(message);
    } finally {
      setBusy(false);
    }
  }

  const settings = state?.settings ?? DEFAULT_VIRTUAL_MIC_SETTINGS;
  const cables = state?.cables ?? [];
  const noCable = (state?.status ?? "notInstalled") === "notInstalled" || cables.length === 0;
  const captureHint = state?.captureHint ?? "CABLE Output";
  const peakPercent = Math.round(Math.min(1, meter.peak) * 100);
  const rmsPercent = Math.round(Math.min(1, meter.rms) * 100);

  async function persist(next: VirtualMicSettings) {
    setState((current) => (current ? { ...current, settings: next } : current));
    await run(() => updateAudioVirtualMicSettings(next));
  }

  return (
    <div className="stack">
      <section className="card stack">
        <div className="row">
          <h2>Virtual Microphone</h2>
          <span className={`pill ${statusClass(state?.status)}`}>
            {state?.statusLabel ?? statusLabel(state?.status)}
          </span>
        </div>
        <p className="muted">
          Send the live mixer (microphone plus soundboard) into a virtual audio cable. Discord and
          games then select the cable&apos;s recording side as their microphone. This never changes
          the Windows default playback or recording device.
        </p>
        <div className="row" style={{ justifyContent: "flex-start", flexWrap: "wrap" }}>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(() => refreshAudioVirtualMicDevices())}
          >
            Refresh devices
          </button>
          <button
            className="btn primary"
            type="button"
            disabled={busy}
            onClick={() => void run(() => reconnectAudioVirtualMic())}
          >
            Reconnect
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
      {state?.mismatchWarning ? (
        <div className="banner" role="status">
          {state.mismatchWarning}
        </div>
      ) : null}
      {state?.feedbackWarning ? (
        <div className="banner error-panel" role="status">
          {state.feedbackWarning}
        </div>
      ) : (
        <div className="banner" role="status">
          Do not also listen to the cable output (for example by setting CABLE Output as your
          speakers). Monitoring the cable while it is the virtual microphone creates a feedback loop
          and you will hear yourself.
        </div>
      )}

      <section className="card stack">
        <div className="row">
          <div>
            <strong>Enable virtual microphone</strong>
            <div className="muted">
              Stream the mixer into the selected cable render endpoint. Start the Audio Mixer so
              microphone and soundboard audio are present.
            </div>
          </div>
          <Toggle
            checked={settings.enabled}
            label="Enable virtual microphone output"
            onChange={(enabled) => void persist({ ...settings, enabled })}
          />
        </div>
        <div className="field">
          <label htmlFor="virtual-mic-device">Cable render device</label>
          <select
            id="virtual-mic-device"
            value={settings.targetDeviceId ?? ""}
            disabled={busy}
            onChange={(event) => {
              const id = event.target.value || null;
              const device = (state?.renderDevices ?? []).find((item) => item.id === id);
              void persist({
                ...settings,
                targetDeviceId: id,
                targetDeviceName: device?.name ?? null,
              });
            }}
          >
            <option value="">Auto-select a detected cable</option>
            {cables.map((cable) => (
              <option key={cable.renderId} value={cable.renderId}>
                {cable.renderName} → {cable.captureName}
              </option>
            ))}
            {(state?.renderDevices ?? [])
              .filter((device) => !cables.some((cable) => cable.renderId === device.id))
              .map((device) => (
                <option key={device.id} value={device.id}>
                  {device.name}
                  {device.isDefault ? " (Windows default — leave unused if possible)" : ""}
                </option>
              ))}
          </select>
        </div>
        <div className="field">
          <label htmlFor="virtual-mic-rate">Output sample rate</label>
          <select
            id="virtual-mic-rate"
            value={settings.sampleRate}
            disabled={busy}
            onChange={(event) =>
              void persist({
                ...settings,
                sampleRate: event.target.value as VirtualMicSampleRate,
              })
            }
          >
            {SAMPLE_RATES.map((rate) => (
              <option key={rate.id} value={rate.id}>
                {rate.label}
              </option>
            ))}
          </select>
          <div className="muted">
            The cable&apos;s own format is set in Windows Sound settings. Match Device follows that
            format. A mismatch is converted and shown as a warning.
            {state?.deviceSampleRate ? ` Current cable format: ${state.deviceSampleRate} Hz.` : ""}
          </div>
        </div>
        <div>
          <strong>Output level</strong>
          <div className="mixer-meter virtual-mic-meter" aria-label="Virtual microphone level meter">
            <div className="mixer-meter-rms" style={{ height: `${rmsPercent}%` }} />
            <div className="mixer-meter-peak" style={{ height: `${peakPercent}%` }} />
          </div>
          <div className="muted">
            Peak {meter.peak.toFixed(2)} · RMS {meter.rms.toFixed(2)}
            {state?.mixerRunning ? "" : " · Start the Audio Mixer to send live audio."}
          </div>
        </div>
        <div className="banner" role="status">
          In Discord, choose <strong>{captureHint}</strong> as your Input Device.
        </div>
      </section>

      <section className="card stack">
        <h2>Setup</h2>
        {noCable ? (
          <>
            <p>
              No virtual cable was detected. Install{" "}
              <a href={state?.downloadUrl ?? "https://vb-audio.com/Cable/"} target="_blank" rel="noreferrer">
                VB-Audio Virtual Cable
              </a>{" "}
              from the official site. The driver is donationware and is not bundled with this app.
            </p>
            <ol className="setup-steps">
              <li>Download VB-CABLE from the official VB-Audio page.</li>
              <li>Run the installer as administrator and reboot.</li>
              <li>
                In Windows Sound settings, set <strong>CABLE Input</strong> and{" "}
                <strong>CABLE Output</strong> to 48 kHz. Leave your real speakers and microphone as
                the Windows defaults.
              </li>
              <li>Return here, select the cable, enable the virtual microphone, and start the Mixer.</li>
              <li>
                In Discord, choose <strong>CABLE Output</strong> as the Input Device.
              </li>
            </ol>
          </>
        ) : (
          <ol className="setup-steps">
            <li>Select the cable render device above (usually CABLE Input).</li>
            <li>Enable the virtual microphone and start the Audio Mixer.</li>
            <li>
              In Discord, OBS, or a game, choose <strong>{captureHint}</strong> as the microphone.
            </li>
            <li>Keep your physical speakers and microphone as the Windows default devices.</li>
          </ol>
        )}
      </section>
    </div>
  );
}

function statusLabel(status: string | undefined): string {
  switch (status) {
    case "installedNotConnected":
      return "Installed but Not Connected";
    case "connectedStreaming":
      return "Connected & Streaming";
    case "deviceDisconnected":
      return "Device Disconnected";
    case "error":
      return "Error";
    default:
      return "Not Installed";
  }
}

function statusClass(status: string | undefined): string {
  switch (status) {
    case "connectedStreaming":
      return "ok";
    case "deviceDisconnected":
    case "error":
    case "notInstalled":
      return "warn";
    default:
      return "";
  }
}
