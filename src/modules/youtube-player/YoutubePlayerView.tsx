import { useState } from "react";
import { validateYoutubeUrl } from "../../lib/ipc";
import type { YoutubeUrl } from "../../types";
import type { ModuleViewProps } from "../registry";

export function YoutubePlayerView({ moduleId }: ModuleViewProps) {
  const [url, setUrl] = useState("");
  const [parsed, setParsed] = useState<YoutubeUrl | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function onValidate() {
    setError(null);
    setParsed(null);
    try {
      const result = await validateYoutubeUrl(url);
      setParsed(result);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  return (
    <div className="stack">
      <div className="page-header">
        <h1>YouTube Player</h1>
        <p>Independent playback with its own output device.</p>
      </div>

      <div className="banner">
        Embedded playback and per-process audio routing are scheduled for Phase 3. Phase 1 can
        validate a YouTube URL for module <code>{moduleId}</code>, and it does not start playback
        or change any audio device.
      </div>

      <section className="card stack">
        <div className="field">
          <label htmlFor="youtube-url">YouTube URL</label>
          <input
            id="youtube-url"
            value={url}
            placeholder="https://www.youtube.com/watch?v=..."
            onChange={(event) => setUrl(event.target.value)}
          />
        </div>
        <div>
          <button className="btn primary" type="button" onClick={() => void onValidate()}>
            Validate URL
          </button>
        </div>
        {parsed ? (
          <p>
            Recognized video <strong>{parsed.videoId}</strong>
            <span className="muted"> · {parsed.canonicalUrl}</span>
          </p>
        ) : null}
        {error ? <p style={{ color: "var(--danger)" }}>{error}</p> : null}
      </section>

      <section className="card">
        <h2>Output device</h2>
        <p className="muted">
          Remembered device and volume are stored in Settings. Routing those values to a real
          playback process is a Phase 3 task.
        </p>
        <button className="btn" type="button" disabled>
          Play
        </button>
      </section>
    </div>
  );
}
