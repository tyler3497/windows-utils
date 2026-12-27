import { useCallback, useEffect, useRef, useState } from "react";
import {
  clearYoutubeFallbackNotice,
  getYoutubePlayerState,
  refreshYoutubeAudioRouting,
  selectYoutubeOutputDevice,
  setYoutubeVolume,
  subscribeYoutubePlayer,
  validateYoutubeUrl,
} from "../../lib/ipc";
import type { YoutubePlayerState, YoutubeUrl } from "../../types";
import type { ModuleViewProps } from "../registry";
import {
  formatPlaybackTime,
  loadYoutubeIframeApi,
  youtubeErrorMessage,
  type YoutubePlayerHandle,
} from "./youtubeApi";

const PLAYER_HOST_ID = "youtube-iframe-host";

export function YoutubePlayerView({ moduleId }: ModuleViewProps) {
  const [url, setUrl] = useState("");
  const [parsed, setParsed] = useState<YoutubeUrl | null>(null);
  const [urlError, setUrlError] = useState<string | null>(null);
  const [playerError, setPlayerError] = useState<string | null>(null);
  const [state, setState] = useState<YoutubePlayerState | null>(null);
  const [title, setTitle] = useState<string | null>(null);
  const [playing, setPlaying] = useState(false);
  const [muted, setMuted] = useState(false);
  const [currentTime, setCurrentTime] = useState(0);
  const [duration, setDuration] = useState(0);
  const [ready, setReady] = useState(false);
  const playerRef = useRef<YoutubePlayerHandle | null>(null);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const pendingVideoId = useRef<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const next = await getYoutubePlayerState();
      setState(next);
    } catch (err) {
      setPlayerError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
    let unlisten: (() => void) | undefined;
    void subscribeYoutubePlayer((next) => {
      setState(next);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, [refresh]);

  useEffect(() => {
    let cancelled = false;
    async function mountPlayer() {
      try {
        const api = await loadYoutubeIframeApi();
        if (cancelled || !hostRef.current) {
          return;
        }
        playerRef.current = new api.Player(PLAYER_HOST_ID, {
          width: "100%",
          height: "100%",
          playerVars: {
            controls: 0,
            rel: 0,
            modestbranding: 1,
            playsinline: 1,
            enablejsapi: 1,
            origin: window.location.origin,
          },
          events: {
            onReady: (event) => {
              const volume = state?.volume ?? 80;
              event.target.setVolume(volume);
              setReady(true);
              if (pendingVideoId.current) {
                event.target.loadVideoById(pendingVideoId.current);
              }
              void refreshYoutubeAudioRouting().then(setState).catch(() => undefined);
            },
            onStateChange: (event) => {
              setPlaying(event.data === api.PlayerState.PLAYING);
              const data = event.target.getVideoData();
              if (data.title) {
                setTitle(data.title);
              }
              setDuration(event.target.getDuration() || 0);
              if (event.data === api.PlayerState.PLAYING) {
                void refreshYoutubeAudioRouting().then(setState).catch(() => undefined);
              }
            },
            onError: (event) => {
              setPlayerError(youtubeErrorMessage(event.data));
            },
          },
        });
      } catch (err) {
        if (!cancelled) {
          setPlayerError(err instanceof Error ? err.message : String(err));
        }
      }
    }
    void mountPlayer();
    return () => {
      cancelled = true;
      playerRef.current?.destroy();
      playerRef.current = null;
    };
    // Mount the official IFrame player once for this view.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!ready) {
      return undefined;
    }
    const timer = window.setInterval(() => {
      const player = playerRef.current;
      if (!player) {
        return;
      }
      setCurrentTime(player.getCurrentTime() || 0);
      setDuration(player.getDuration() || 0);
      setMuted(player.isMuted());
    }, 250);
    return () => window.clearInterval(timer);
  }, [ready]);

  useEffect(() => {
    if (ready && playerRef.current && state) {
      playerRef.current.setVolume(state.volume);
    }
  }, [ready, state]);

  async function onLoad() {
    setUrlError(null);
    setPlayerError(null);
    try {
      const result = await validateYoutubeUrl(url);
      setParsed(result);
      pendingVideoId.current = result.videoId;
      if (playerRef.current) {
        playerRef.current.loadVideoById(result.videoId);
        setTitle(null);
        void refreshYoutubeAudioRouting().then(setState).catch(() => undefined);
      }
    } catch (err) {
      setParsed(null);
      setUrlError(err instanceof Error ? err.message : String(err));
    }
  }

  async function onSelectDevice(deviceId: string) {
    try {
      setState(await selectYoutubeOutputDevice(deviceId));
    } catch (err) {
      setPlayerError(err instanceof Error ? err.message : String(err));
    }
  }

  async function onVolume(volume: number) {
    playerRef.current?.setVolume(volume);
    try {
      setState(await setYoutubeVolume(volume));
    } catch (err) {
      setPlayerError(err instanceof Error ? err.message : String(err));
    }
  }

  function togglePlay() {
    const player = playerRef.current;
    if (!player) {
      return;
    }
    if (playing) {
      player.pauseVideo();
    } else {
      player.playVideo();
    }
  }

  function toggleMute() {
    const player = playerRef.current;
    if (!player) {
      return;
    }
    if (player.isMuted()) {
      player.unMute();
      setMuted(false);
    } else {
      player.mute();
      setMuted(true);
    }
  }

  function onSeek(value: number) {
    playerRef.current?.seekTo(value, true);
    setCurrentTime(value);
  }

  async function toggleFullscreen() {
    const stage = stageRef.current;
    if (!stage) {
      return;
    }
    if (document.fullscreenElement) {
      await document.exitFullscreen();
    } else if (stage.requestFullscreen) {
      await stage.requestFullscreen();
    }
  }

  const boundName = state?.boundDevice?.name ?? "Windows default output";
  const defaultName = state?.defaultDevice?.name ?? "No default playback device";

  return (
    <div className="stack">
      <div className="page-header">
        <h1>YouTube Player</h1>
        <p>Official embedded playback with an independent Windows output device.</p>
      </div>

      {state?.fallbackNotice ? (
        <div className="banner" role="status">
          <div className="row">
            <span>{state.fallbackNotice}</span>
            <button
              className="btn"
              type="button"
              onClick={() => void clearYoutubeFallbackNotice().then(setState)}
            >
              Dismiss
            </button>
          </div>
        </div>
      ) : null}

      {urlError ? <div className="error-panel">{urlError}</div> : null}
      {playerError ? <div className="error-panel">{playerError}</div> : null}
      {state?.lastError ? <div className="error-panel">{state.lastError}</div> : null}

      <section className="card stack">
        <div className="field">
          <label htmlFor="youtube-url">YouTube URL</label>
          <input
            id="youtube-url"
            value={url}
            placeholder="https://www.youtube.com/watch?v=... or https://youtu.be/..."
            onChange={(event) => setUrl(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                void onLoad();
              }
            }}
          />
        </div>
        <div className="row">
          <button className="btn primary" type="button" onClick={() => void onLoad()}>
            Load video
          </button>
          {parsed ? (
            <span className="muted">
              Ready to play <strong>{parsed.videoId}</strong>
            </span>
          ) : (
            <span className="muted">Supports watch, share, shorts, and embed links.</span>
          )}
        </div>
      </section>

      <section className="card stack youtube-stage" ref={stageRef}>
        <div className="row">
          <div>
            <div className="muted">Now playing</div>
            <h2>{title ?? "No video loaded"}</h2>
          </div>
          <span className="pill">{moduleId}</span>
        </div>
        <div className="youtube-frame">
          <div id={PLAYER_HOST_ID} ref={hostRef} />
        </div>
        <div className="youtube-controls">
          <button className="btn primary" type="button" disabled={!ready} onClick={togglePlay}>
            {playing ? "Pause" : "Play"}
          </button>
          <button className="btn" type="button" disabled={!ready} onClick={toggleMute}>
            {muted ? "Unmute" : "Mute"}
          </button>
          <label className="youtube-slider">
            <span>Volume</span>
            <input
              type="range"
              min={0}
              max={100}
              value={state?.volume ?? 80}
              onChange={(event) => void onVolume(Number(event.target.value))}
            />
            <span>{state?.volume ?? 80}</span>
          </label>
          <button className="btn" type="button" onClick={() => void toggleFullscreen()}>
            Fullscreen
          </button>
        </div>
        <label className="youtube-slider">
          <span>{formatPlaybackTime(currentTime)}</span>
          <input
            type="range"
            min={0}
            max={Math.max(duration, 0)}
            step={0.1}
            value={Math.min(currentTime, duration || 0)}
            disabled={!ready || duration <= 0}
            onChange={(event) => onSeek(Number(event.target.value))}
          />
          <span>{formatPlaybackTime(duration)}</span>
        </label>
      </section>

      <section className="card stack">
        <div className="row">
          <div>
            <h2>Audio output device</h2>
            <p className="muted">
              Player output: <strong>{boundName}</strong>
              <span> · Windows default: {defaultName}</span>
            </p>
          </div>
        </div>
        <div className="device-list">
          {(state?.devices ?? []).map((device) => {
            const bound = state?.boundDevice?.id === device.id;
            return (
              <button
                key={device.id}
                className={`device-row ${bound ? "active" : ""}`}
                type="button"
                onClick={() => void onSelectDevice(device.id)}
              >
                <span>{device.name}</span>
                <span className="youtube-device-pills">
                  {bound ? <span className="pill ok">Player output</span> : null}
                  {device.isDefault ? <span className="pill">Windows default</span> : null}
                  {!bound && !device.isDefault ? <span className="pill">Available</span> : null}
                </span>
              </button>
            );
          })}
          {state && state.devices.length === 0 ? (
            <p className="muted">No active playback devices were found.</p>
          ) : null}
        </div>
      </section>
    </div>
  );
}
