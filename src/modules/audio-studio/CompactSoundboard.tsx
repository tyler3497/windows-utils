import { useCallback, useEffect, useMemo, useState } from "react";
import {
  closeCompactSoundboard,
  getSoundboardState,
  playSoundboardButton,
  stopAllSoundboard,
  subscribeSoundboard,
  subscribeSoundboardPlayback,
  updateSoundboardSettings,
} from "../../lib/ipc";
import { subscribeSafely } from "../../lib/subscribe";
import type { SoundboardState } from "../../types";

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

  return (
    <div className="compact-soundboard stack">
      <div className="row" style={{ flexWrap: "wrap", gap: 8 }}>
        <strong>Soundboard</strong>
        <button className="btn primary" type="button" onClick={() => void stopAllSoundboard().then(setState)}>
          Stop All
        </button>
        <button className="btn" type="button" onClick={() => void closeCompactSoundboard()}>
          Close
        </button>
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
      <div className="field">
        <label htmlFor="compact-master">
          Master volume ({Math.round((state?.settings.masterVolume ?? 1) * 100)}%)
        </label>
        <input
          id="compact-master"
          type="range"
          min={0}
          max={1}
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
      <div className="soundboard-grid compact-grid">
        {buttons.map((button) => {
          const playing = (state?.playback.voices ?? []).some(
            (voice) => voice.buttonId === button.id && voice.status === "playing",
          );
          return (
            <button
              key={button.id}
              className={`soundboard-button compact-button ${playing ? "playing" : ""} ${
                button.missing ? "missing" : ""
              }`}
              type="button"
              style={{ borderColor: button.color }}
              disabled={button.missing}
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
              <span className="muted">{button.missing ? "Missing clip" : button.clipName ?? "Clip"}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
