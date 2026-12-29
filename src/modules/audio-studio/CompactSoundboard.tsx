import { useCallback, useEffect, useMemo, useState } from "react";
import { Square, X } from "lucide-react";
import { Toggle } from "../../components/Toggle";
import {
  closeCompactSoundboard,
  getSettings,
  getSoundboardState,
  pauseSoundboardButton,
  playSoundboardButton,
  restartSoundboardButton,
  resumeSoundboardButton,
  setSoundboardButtonLoop,
  stopAllSoundboard,
  stopSoundboardButton,
  subscribeSoundboard,
  subscribeSoundboardPlayback,
  updateSoundboardSettings,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
import { applyTheme, subscribeSystemTheme } from "../../lib/theme";
import type { SoundboardState } from "../../types";
import { MAX_SOUNDBOARD_VOLUME } from "../../lib/audioMath";
import { SoundboardTransport, soundboardButtonSubtitle } from "./SoundboardTransport";

export function CompactSoundboard() {
  const [state, setState] = useState<SoundboardState | null>(null);
  const [pageId, setPageId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const next = await getSoundboardState();
      setState(next);
      setError(next.lastError);
      setPageId((current) => current ?? next.pages[0]?.id ?? null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void getSettings()
      .then((settings) => {
        applyTheme(settings.theme);
        if (settings.theme === "system") {
          return subscribeSystemTheme(() => applyTheme("system"));
        }
        return undefined;
      })
      .catch(() => applyTheme("system"));
  }, []);

  useEffect(() => {
    void refresh();
    const unlistenState = subscribeSafely(subscribeSoundboard, (next) => {
      setState(next);
      setError(next.lastError);
    });
    const unlistenPlayback = subscribeSafely(subscribeSoundboardPlayback, (playback) => {
      setState((current) => (current ? { ...current, playback } : current));
    });
    return () => {
      unlistenState();
      unlistenPlayback();
    };
  }, [refresh]);

  const pages = state?.pages ?? [];
  const activePage = pages.find((page) => page.id === pageId) ?? pages[0] ?? null;
  const buttons = useMemo(() => {
    return (state?.buttons ?? [])
      .filter((button) => !activePage || button.pageId === activePage.id)
      .sort((left, right) => left.sortOrder - right.sortOrder);
  }, [state?.buttons, activePage]);
  const masterPercent = Math.round((state?.settings.masterVolume ?? 1) * 100);

  return (
    <div className="compact-soundboard stack">
      <div className="row" style={{ flexWrap: "wrap", gap: 8 }}>
        <strong>Soundboard</strong>
        <div className="row" style={{ gap: 8, justifyContent: "flex-end" }}>
          <button
            className="btn primary"
            type="button"
            title="Stop every playing sound"
            onClick={() => void stopAllSoundboard().then(setState)}
          >
            <Square size={14} />
            Stop All
          </button>
          <button
            className="btn"
            type="button"
            title="Close the compact soundboard"
            onClick={() => void closeCompactSoundboard()}
          >
            <X size={14} />
            Close
          </button>
        </div>
      </div>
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
      <div className="row">
        <div>
          <strong>Hear clips myself</strong>
          <div className="muted">
            {state?.monitorStatusMessage ?? "Second output for local monitoring."}
          </div>
        </div>
        <Toggle
          checked={state?.settings.monitorEnabled ?? false}
          label="Enable soundboard monitor output"
          onChange={(monitorEnabled) => {
            if (!state) {
              return;
            }
            void updateSoundboardSettings({ ...state.settings, monitorEnabled }).then(setState);
          }}
        />
      </div>
      <div className="field">
        <label htmlFor="compact-monitor">
          Monitor volume ({Math.round((state?.settings.monitorVolume ?? 1) * 100)}%)
        </label>
        <input
          id="compact-monitor"
          type="range"
          min={0}
          max={MAX_SOUNDBOARD_VOLUME}
          step={0.01}
          value={state?.settings.monitorVolume ?? 1}
          disabled={!state}
          onChange={(event) => {
            const monitorVolume = Number(event.target.value);
            setState((current) =>
              current
                ? { ...current, settings: { ...current.settings, monitorVolume } }
                : current,
            );
          }}
          onMouseUp={(event) => {
            if (!state) {
              return;
            }
            const monitorVolume = Number((event.target as HTMLInputElement).value);
            void updateSoundboardSettings({ ...state.settings, monitorVolume }).then(setState);
          }}
        />
      </div>
      <div className="field">
        <label htmlFor="compact-master">Master volume ({masterPercent}%)</label>
        <input
          id="compact-master"
          type="range"
          min={0}
          max={MAX_SOUNDBOARD_VOLUME}
          step={0.01}
          value={state?.settings.masterVolume ?? 1}
          disabled={!state}
          onChange={(event) => {
            const masterVolume = Number(event.target.value);
            setState((current) =>
              current ? { ...current, settings: { ...current.settings, masterVolume } } : current,
            );
          }}
          onMouseUp={(event) => {
            if (!state) {
              return;
            }
            const masterVolume = Number((event.target as HTMLInputElement).value);
            void updateSoundboardSettings({ ...state.settings, masterVolume }).then(setState);
          }}
        />
      </div>
      {error ? (
        <div className="error-panel" role="alert">
          {error}
        </div>
      ) : null}
      {buttons.length === 0 ? (
        <p className="muted">No buttons on this page yet. Add some from the main Soundboard tab.</p>
      ) : (
        <div className="soundboard-grid compact-grid">
          {buttons.map((button) => {
            const voices = (state?.playback.voices ?? []).filter(
              (voice) => voice.buttonId === button.id,
            );
            const playing = voices.some((voice) => voice.status === "playing");
            const paused = voices.some((voice) => voice.status === "paused");
            return (
              <article
                key={button.id}
                className={`soundboard-button compact-button ${playing ? "playing" : ""} ${
                  paused ? "paused" : ""
                } ${button.missing ? "missing" : ""}`}
                style={{ borderColor: button.color }}
              >
                <button
                  className="soundboard-trigger"
                  type="button"
                  disabled={button.missing}
                  title={button.missing ? "Clip file is missing" : `Play ${button.name}`}
                  onClick={() =>
                    void playSoundboardButton(button.id)
                      .then(setState)
                      .catch((err: unknown) =>
                        setError(err instanceof Error ? err.message : String(err)),
                      )
                  }
                >
                  <span className="soundboard-swatch" style={{ background: button.color }} />
                  <strong>{button.name}</strong>
                  {soundboardButtonSubtitle(button) ? (
                    <span className="muted">{soundboardButtonSubtitle(button)}</span>
                  ) : null}
                </button>
                <SoundboardTransport
                  voices={voices}
                  looping={button.loopEnabled}
                  disabled={button.missing}
                  onPause={() => void pauseSoundboardButton(button.id).then(setState)}
                  onResume={() => void resumeSoundboardButton(button.id).then(setState)}
                  onRestart={() => void restartSoundboardButton(button.id).then(setState)}
                  onStop={() => void stopSoundboardButton(button.id).then(setState)}
                  onToggleLoop={() =>
                    void setSoundboardButtonLoop(button.id, !button.loopEnabled).then(setState)
                  }
                />
              </article>
            );
          })}
        </div>
      )}
    </div>
  );
}
