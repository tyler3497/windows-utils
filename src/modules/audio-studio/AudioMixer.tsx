import { useCallback, useEffect, useState } from "react";
import { Toggle } from "../../components/Toggle";
import {
  clearAudioMixerClips,
  getAudioMixerState,
  refreshAudioMixerDevices,
  startAudioMixer,
  stopAudioMixer,
  subscribeAudioMixer,
  subscribeAudioMixerMeters,
  subscribeAudioMixerStatus,
  updateAudioMixerControls,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
import type {
  AudioMixerChannelMeter,
  AudioMixerControls,
  AudioMixerMeters,
  AudioMixerMonitorMode,
  AudioMixerState,
} from "../../types";
import { DEFAULT_AUDIO_MIXER_CONTROLS, EMPTY_AUDIO_MIXER_METERS } from "../../types";

const MONITOR_MODES: { id: AudioMixerMonitorMode; label: string }[] = [
  { id: "soundboardOnly", label: "Soundboard Only" },
  { id: "fullMix", label: "Full Mix" },
];

export function AudioMixer() {
  const [state, setState] = useState<AudioMixerState | null>(null);
  const [meters, setMeters] = useState<AudioMixerMeters>(EMPTY_AUDIO_MIXER_METERS);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const next = await getAudioMixerState();
      setState(next);
      setMeters(next.meters);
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
    const unlistenState = subscribeSafely(subscribeAudioMixer, (next) => {
      setState(next);
      setMeters(next.meters);
      setError(next.lastError);
      if (next.lastNotice) {
        setNotice(next.lastNotice);
      }
    });
    const unlistenMeters = subscribeSafely(subscribeAudioMixerMeters, (next) => {
      setMeters(next);
    });
    const unlistenStatus = subscribeSafely(subscribeAudioMixerStatus, (status) => {
      setState((current) => (current ? { ...current, status } : current));
    });
    return () => {
      unlistenState();
      unlistenMeters();
      unlistenStatus();
    };
  }, [refresh]);

  async function run(action: () => Promise<AudioMixerState>) {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      setState(next);
      setMeters(next.meters);
      setError(next.lastError);
      setNotice(next.lastNotice);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      try {
        const next = await getAudioMixerState();
        setState(next);
        setMeters(next.meters);
      } catch {
        // Keep the original action error if the refresh also fails.
      }
      setError(message);
    } finally {
      setBusy(false);
    }
  }

  const controls = state?.controls ?? DEFAULT_AUDIO_MIXER_CONTROLS;
  const running = state?.status === "running";

  async function persist(next: AudioMixerControls) {
    setState((current) => (current ? { ...current, controls: next } : current));
    await run(() => updateAudioMixerControls(next));
  }

  return (
    <div className="stack">
      <section className="card stack">
        <div className="row">
          <h2>Audio Mixer</h2>
          <span className={`pill ${statusClass(state?.status)}`}>{statusLabel(state?.status)}</span>
        </div>
        <p className="muted">
          Mix the live microphone with soundboard playback on a background audio thread. The mixer
          never changes the Windows default recording or playback device.
        </p>
        <div className="row" style={{ justifyContent: "flex-start", flexWrap: "wrap" }}>
          <button
            className="btn primary"
            type="button"
            disabled={busy || running}
            title="Start the live microphone and soundboard mixer"
            onClick={() => void run(() => startAudioMixer())}
          >
            Start mixer
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy || !running}
            title="Stop the mixer"
            onClick={() => void run(() => stopAudioMixer())}
          >
            Stop mixer
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(() => refreshAudioMixerDevices())}
          >
            Refresh devices
          </button>
          <button
            className="btn"
            type="button"
            disabled={busy}
            onClick={() => void run(() => clearAudioMixerClips())}
          >
            Clear clip indicators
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
      {state?.feedback.warning ? (
        <div className={`banner ${state.feedback.blocked ? "error-panel" : ""}`} role="status">
          {state.feedback.warning}
        </div>
      ) : null}

      <section className="card stack">
        <div className="row">
          <h2>Microphone input</h2>
        </div>
        <div className="field">
          <label htmlFor="mixer-mic-device">Physical microphone</label>
          <select
            id="mixer-mic-device"
            value={controls.micDeviceId ?? ""}
            disabled={busy}
            onChange={(event) =>
              void persist({
                ...controls,
                micDeviceId: event.target.value || null,
              })
            }
          >
            <option value="">Default microphone</option>
            {(state?.captureDevices ?? []).map((device) => (
              <option key={device.id} value={device.id}>
                {device.name}
                {device.isDefault ? " (default)" : ""}
              </option>
            ))}
          </select>
        </div>
        <div className="row">
          <div>
            <strong>Clipping protection</strong>
            <div className="muted">Soft-limit the mixed master output to prevent harsh clipping.</div>
          </div>
          <Toggle
            checked={controls.limiterEnabled}
            label="Enable clipping protection"
            onChange={(limiterEnabled) => void persist({ ...controls, limiterEnabled })}
          />
        </div>
      </section>

      <section className="mixer-strips">
        <ChannelStrip
          title="Microphone"
          volume={controls.micVolume}
          muted={controls.micMuted}
          meter={meters.mic}
          disabled={busy}
          onVolume={(micVolume) => setState((current) =>
            current ? { ...current, controls: { ...current.controls, micVolume } } : current,
          )}
          onVolumeCommit={(micVolume) => void persist({ ...controls, micVolume })}
          onMute={(micMuted) => void persist({ ...controls, micMuted })}
        />
        <ChannelStrip
          title="Soundboard"
          volume={controls.soundboardVolume}
          muted={controls.soundboardMuted}
          meter={meters.soundboard}
          disabled={busy}
          onVolume={(soundboardVolume) =>
            setState((current) =>
              current
                ? { ...current, controls: { ...current.controls, soundboardVolume } }
                : current,
            )
          }
          onVolumeCommit={(soundboardVolume) => void persist({ ...controls, soundboardVolume })}
          onMute={(soundboardMuted) => void persist({ ...controls, soundboardMuted })}
        />
        <ChannelStrip
          title="Master"
          volume={controls.masterVolume}
          muted={controls.masterMuted}
          meter={meters.master}
          disabled={busy}
          onVolume={(masterVolume) =>
            setState((current) =>
              current ? { ...current, controls: { ...current.controls, masterVolume } } : current,
            )
          }
          onVolumeCommit={(masterVolume) => void persist({ ...controls, masterVolume })}
          onMute={(masterMuted) => void persist({ ...controls, masterMuted })}
        />
      </section>

      <section className="card stack">
        <div className="row">
          <h2>Local monitoring</h2>
          <Toggle
            checked={controls.monitorEnabled}
            label="Enable local monitoring"
            onChange={(monitorEnabled) => void persist({ ...controls, monitorEnabled })}
          />
        </div>
        <p className="muted">
          Hear the mixer on a physical output. Soundboard Only avoids playing the live microphone
          through speakers. Direct soundboard playback pauses while the mixer is running so clips do
          not double-play.
        </p>
        <div className="field">
          <label htmlFor="mixer-monitor-device">Monitor output device</label>
          <select
            id="mixer-monitor-device"
            value={controls.monitorDeviceId ?? ""}
            disabled={busy || !controls.monitorEnabled}
            onChange={(event) =>
              void persist({
                ...controls,
                monitorDeviceId: event.target.value || null,
              })
            }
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
        <div className="mode-pills">
          {MONITOR_MODES.map((mode) => (
            <button
              key={mode.id}
              className={`btn ${controls.monitorMode === mode.id ? "primary" : ""}`}
              type="button"
              disabled={busy || !controls.monitorEnabled}
              onClick={() => void persist({ ...controls, monitorMode: mode.id })}
            >
              {mode.label}
            </button>
          ))}
        </div>
        <div className="field">
          <label htmlFor="mixer-monitor-volume">
            Monitor volume ({Math.round(controls.monitorVolume * 100)}%)
          </label>
          <input
            id="mixer-monitor-volume"
            type="range"
            min={0}
            max={1}
            step={0.01}
            value={controls.monitorVolume}
            disabled={busy || !controls.monitorEnabled}
            onChange={(event) => {
              const monitorVolume = Number(event.target.value);
              setState((current) =>
                current
                  ? { ...current, controls: { ...current.controls, monitorVolume } }
                  : current,
              );
            }}
            onMouseUp={(event) => {
              const monitorVolume = Number((event.target as HTMLInputElement).value);
              void persist({ ...controls, monitorVolume });
            }}
            onKeyUp={(event) => {
              const monitorVolume = Number((event.target as HTMLInputElement).value);
              void persist({ ...controls, monitorVolume });
            }}
          />
        </div>
      </section>
    </div>
  );
}

function ChannelStrip({
  title,
  volume,
  muted,
  meter,
  disabled,
  onVolume,
  onVolumeCommit,
  onMute,
}: {
  title: string;
  volume: number;
  muted: boolean;
  meter: AudioMixerChannelMeter;
  disabled: boolean;
  onVolume: (volume: number) => void;
  onVolumeCommit: (volume: number) => void;
  onMute: (muted: boolean) => void;
}) {
  const peakPercent = Math.round(Math.min(1, meter.peak) * 100);
  const rmsPercent = Math.round(Math.min(1, meter.rms) * 100);
  return (
    <section className="card mixer-strip stack">
      <div className="row">
        <h2>{title}</h2>
        {meter.clipped ? <span className="pill warn">Clip</span> : <span className="pill">OK</span>}
      </div>
      <div className="mixer-meter" aria-label={`${title} level meter`}>
        <div className="mixer-meter-rms" style={{ height: `${rmsPercent}%` }} />
        <div className="mixer-meter-peak" style={{ height: `${peakPercent}%` }} />
      </div>
      <div className="muted">
        Peak {meter.peak.toFixed(2)} · RMS {meter.rms.toFixed(2)}
      </div>
      <div className="field">
        <label htmlFor={`mixer-${title}-volume`}>Volume ({Math.round(volume * 100)}%)</label>
        <input
          id={`mixer-${title}-volume`}
          type="range"
          min={0}
          max={1}
          step={0.01}
          value={volume}
          disabled={disabled}
          onChange={(event) => onVolume(Number(event.target.value))}
          onMouseUp={(event) => onVolumeCommit(Number((event.target as HTMLInputElement).value))}
          onKeyUp={(event) => onVolumeCommit(Number((event.target as HTMLInputElement).value))}
        />
      </div>
      <div className="row">
        <strong>Mute</strong>
        <Toggle checked={muted} label={`Mute ${title}`} onChange={onMute} />
      </div>
    </section>
  );
}

function statusLabel(status: string | undefined): string {
  switch (status) {
    case "running":
      return "Running";
    case "deviceDisconnected":
      return "Device Disconnected";
    case "error":
      return "Error";
    default:
      return "Stopped";
  }
}

function statusClass(status: string | undefined): string {
  switch (status) {
    case "running":
      return "ok";
    case "deviceDisconnected":
    case "error":
      return "warn";
    default:
      return "";
  }
}
