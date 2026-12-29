import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Maximize2,
  Pause,
  Play,
  Repeat,
  SkipBack,
  SkipForward,
  Square,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { EmptyState } from "../../components/EmptyState";
import { IconButton } from "../../components/IconButton";
import {
  clampGainDb,
  dbToGain,
  gainToDb,
  MAX_GAIN_DB,
  MIN_GAIN_DB,
  SLIDER_MAX_GAIN_DB,
  WARN_GAIN_DB,
} from "../../lib/audioMath";
import {
  deleteAudioClip,
  exportAudioClip,
  getAudioClipEditorState,
  getAudioWaveform,
  importAudioClip,
  pauseAudioPreview,
  playAudioPreview,
  previewAudioSelection,
  setAudioPreviewLoop,
  saveAudioClip,
  saveAudioClipAs,
  seekAudioPreview,
  selectAudioClip,
  setAudioPreviewSelection,
  splitAudioClip,
  stopAudioPreview,
  subscribeAudioPlayhead,
  addClipToSoundboard,
  getSoundboardState,
  updateAudioClipMeta,
  updateAudioClipRecipe,
  trimAudioClipToSelection,
  cutAudioClipSelection,
  normalizeAudioClipGain,
} from "../../lib/ipc";
import type { SoundboardPage } from "../../types";
import { subscribeSafely } from "../../lib/subscribe";
import type { ClipEditorState, ClipRecord, EditRecipe, WaveformPeak } from "../../types";
import { DEFAULT_EDIT_RECIPE } from "../../types";
import { formatTime, WaveformCanvas } from "./WaveformCanvas";

interface ClipEditorProps {
  initialClipId?: string | null;
}

export function ClipEditor({ initialClipId }: ClipEditorProps) {
  const [state, setState] = useState<ClipEditorState | null>(null);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [peaks, setPeaks] = useState<WaveformPeak[]>([]);
  const [viewStart, setViewStart] = useState(0);
  const [viewEnd, setViewEnd] = useState(1);
  const [selectionStart, setSelectionStart] = useState<number | null>(null);
  const [selectionEnd, setSelectionEnd] = useState<number | null>(null);
  const [playhead, setPlayhead] = useState(0);
  const [draftRecipe, setDraftRecipe] = useState<EditRecipe>(DEFAULT_EDIT_RECIPE);
  const [newCategory, setNewCategory] = useState("");
  const [soundboardPages, setSoundboardPages] = useState<SoundboardPage[]>([]);
  const [soundboardPageId, setSoundboardPageId] = useState("");
  const previewTimer = useMemo(() => ({ current: 0 as number | undefined }), []);
  const [loopEnabled, setLoopEnabled] = useState(false);
  const [gainDraftDb, setGainDraftDb] = useState(0);

  const selected = state?.selected ?? null;
  const refresh = useCallback(async () => {
    try {
      const next = await getAudioClipEditorState(query, category || undefined);
      setState(next);
      setError(next.lastError);
      if (next.selected) {
        setDraftRecipe({ ...DEFAULT_EDIT_RECIPE, ...next.selected.editRecipe });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [query, category]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    void getSoundboardState()
      .then((board) => {
        setSoundboardPages(board.pages);
        setSoundboardPageId((current) => current || board.pages[0]?.id || "");
      })
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!initialClipId) {
      return;
    }
    void selectAudioClip(initialClipId)
      .then((next) => {
        setState(next);
        if (next.selected) {
          setDraftRecipe({ ...DEFAULT_EDIT_RECIPE, ...next.selected.editRecipe });
        }
      })
      .catch((err: unknown) => {
        setError(err instanceof Error ? err.message : String(err));
      });
  }, [initialClipId]);

  useEffect(() => {
    return subscribeSafely(subscribeAudioPlayhead, (playback) => {
      setPlayhead(playback.positionSeconds);
      setState((current) => (current ? { ...current, playback } : current));
    });
  }, []);

  useEffect(() => {
    if (!selected || selected.missing) {
      setPeaks([]);
      return;
    }
    const span = Math.max(0.05, viewEnd - viewStart);
    void getAudioWaveform(selected.id, viewStart, viewEnd, Math.max(64, Math.floor(span * 80)))
      .then((view) => {
        setPeaks(view.peaks);
        setViewEnd((current) =>
          current <= viewStart || current > view.durationSeconds
            ? view.durationSeconds
            : current,
        );
      })
      .catch((err: unknown) => {
        setError(err instanceof Error ? err.message : String(err));
      });
  }, [selected, viewStart, viewEnd, draftRecipe]);

  const renderedDuration = selected
    ? selected.renderedDurationSeconds || selected.durationSeconds
    : 0;

  useEffect(() => {
    if (!selected) {
      return;
    }
    setViewStart(0);
    setViewEnd(Math.max(0.05, renderedDuration));
    setSelectionStart(null);
    setSelectionEnd(null);
    setPlayhead(0);
    setLoopEnabled(false);
    void setAudioPreviewLoop(false);
  }, [selected?.id]);

  useEffect(() => {
    if (!selected) {
      return;
    }
    setViewStart(0);
    setViewEnd(Math.max(0.05, renderedDuration));
    setSelectionStart(null);
    setSelectionEnd(null);
  }, [renderedDuration]);

  async function run(action: () => Promise<ClipEditorState>) {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      setState(next);
      setNotice(next.lastNotice);
      if (next.selected) {
        setDraftRecipe({ ...DEFAULT_EDIT_RECIPE, ...next.selected.editRecipe });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function applyRecipe(next: EditRecipe) {
    if (!selected) {
      return;
    }
    setDraftRecipe(next);
    await run(() => updateAudioClipRecipe(selected.id, next));
  }

  function previewRecipe(next: EditRecipe) {
    setDraftRecipe(next);
    if (!selected || selected.missing) {
      return;
    }
    window.clearTimeout(previewTimer.current);
    previewTimer.current = window.setTimeout(() => {
      void applyRecipe(next);
    }, 180);
  }

  const gainDb = gainToDb(draftRecipe.gain);
  const playing = state?.playback.status === "playing";
  const paused = state?.playback.status === "paused";

  const hasSelection =
    selectionStart != null && selectionEnd != null && selectionEnd - selectionStart > 0.005;

  const filtered = useMemo(() => state?.clips ?? [], [state?.clips]);

  useEffect(() => {
    setGainDraftDb(Number(gainDb.toFixed(1)));
  }, [gainDb, selected?.id]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      const target = event.target as HTMLElement | null;
      if (target && ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName)) {
        return;
      }
      if (!selected || selected.missing) {
        return;
      }
      if (event.code === "Space") {
        event.preventDefault();
        if (playing) {
          void pauseAudioPreview();
        } else {
          void playAudioPreview().then((playback) => setPlayhead(playback.positionSeconds));
        }
      } else if (event.key === "Home") {
        event.preventDefault();
        setPlayhead(0);
        void seekAudioPreview(0);
      } else if (event.key === "End") {
        event.preventDefault();
        setPlayhead(renderedDuration);
        void seekAudioPreview(renderedDuration);
      } else if (event.key === "0" || event.code === "Digit0" || event.code === "Numpad0") {
        event.preventDefault();
        setViewStart(0);
        setViewEnd(Math.max(0.05, renderedDuration));
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected, playing, renderedDuration]);

  return (
    <div className="clip-editor">
      <aside className="card stack clip-sidebar">
        <div className="row">
          <h2>Clip library</h2>
          <button
            className="btn primary"
            type="button"
            disabled={busy}
            onClick={() => void run(() => importAudioClip())}
          >
            Import audio
          </button>
        </div>
        <div className="field">
          <label htmlFor="clip-search">Search</label>
          <input
            id="clip-search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Name or description"
          />
        </div>
        <div className="field">
          <label htmlFor="clip-category-filter">Category</label>
          <select
            id="clip-category-filter"
            value={category}
            onChange={(event) => setCategory(event.target.value)}
          >
            <option value="">All categories</option>
            {(state?.categories ?? []).map((entry) => (
              <option key={entry} value={entry}>
                {entry}
              </option>
            ))}
          </select>
        </div>
        {filtered.length === 0 ? (
          <EmptyState
            title="No clips yet"
            description="Save an instant replay or import WAV, MP3, OGG, FLAC, or AAC audio."
          />
        ) : (
          <div className="device-list">
            {filtered.map((clip) => (
              <button
                key={clip.id}
                className={`device-row ${selected?.id === clip.id ? "active" : ""}`}
                type="button"
                onClick={() => void run(() => selectAudioClip(clip.id))}
              >
                <div>
                  <strong>{clip.name}</strong>
                  <div className="muted">
                    {(clip.renderedDurationSeconds || clip.durationSeconds).toFixed(1)}s
                    {clip.category ? ` · ${clip.category}` : ""}
                    {clip.missing ? " · missing" : ""}
                  </div>
                </div>
                {clip.missing ? <span className="pill warn">Missing</span> : null}
              </button>
            ))}
          </div>
        )}
      </aside>

      <section className="stack clip-main">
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

        {!selected ? (
          <EmptyState
            title="Select a clip"
            description="Choose a clip from the library to edit, preview, and export."
          />
        ) : (
          <>
            <section className="card stack">
              <div className="row">
                <h2>{selected.name}</h2>
                {selected.missing ? <span className="pill warn">Missing file</span> : null}
              </div>
              {selected.missing ? (
                <p className="danger-text">
                  The original audio file is missing. Metadata is kept so you can rename or delete
                  the clip, but playback and editing are unavailable.
                </p>
              ) : (
                <>
                  <WaveformCanvas
                    peaks={peaks}
                    durationSeconds={renderedDuration}
                    viewStart={viewStart}
                    viewEnd={Math.min(renderedDuration, viewEnd)}
                    playhead={playhead}
                    selectionStart={selectionStart}
                    selectionEnd={selectionEnd}
                    onSeek={(seconds) => {
                      setPlayhead(seconds);
                      void seekAudioPreview(seconds);
                    }}
                    onSelectionChange={(start, end) => {
                      setSelectionStart(start);
                      setSelectionEnd(end);
                      void setAudioPreviewSelection(start, end);
                    }}
                  />
                  <div className="transport-bar">
                    <div className="transport-group">
                      <IconButton
                        label="Skip to start (Home)"
                        icon={<SkipBack size={18} />}
                        disabled={busy}
                        onClick={() => {
                          setPlayhead(0);
                          void seekAudioPreview(0);
                        }}
                      />
                      <IconButton
                        label={playing ? "Pause (Space)" : "Play (Space)"}
                        icon={playing ? <Pause size={18} /> : <Play size={18} />}
                        primary
                        disabled={busy}
                        onClick={() => {
                          if (playing) {
                            void pauseAudioPreview();
                          } else {
                            void playAudioPreview().then((playback) =>
                              setPlayhead(playback.positionSeconds),
                            );
                          }
                        }}
                      />
                      <IconButton
                        label="Stop"
                        icon={<Square size={18} />}
                        disabled={busy || (!playing && !paused)}
                        onClick={() => void stopAudioPreview()}
                      />
                      <IconButton
                        label="Skip to end (End)"
                        icon={<SkipForward size={18} />}
                        disabled={busy}
                        onClick={() => {
                          setPlayhead(renderedDuration);
                          void seekAudioPreview(renderedDuration);
                        }}
                      />
                      <IconButton
                        label={loopEnabled ? "Loop on" : "Loop off"}
                        icon={<Repeat size={18} />}
                        active={loopEnabled}
                        disabled={busy}
                        onClick={() => {
                          const next = !loopEnabled;
                          setLoopEnabled(next);
                          void setAudioPreviewLoop(next);
                        }}
                      />
                      <button
                        className="btn"
                        type="button"
                        disabled={!hasSelection || busy}
                        title="Play the selected range"
                        onClick={() => void previewAudioSelection()}
                      >
                        Play selection
                      </button>
                    </div>
                    <div className="time-readout" aria-live="off">
                      {formatTime(playhead)} / {formatTime(renderedDuration)}
                    </div>
                    <div className="transport-group">
                      <IconButton
                        label="Zoom in"
                        icon={<ZoomIn size={18} />}
                        onClick={() => {
                          const span = Math.max(0.05, (viewEnd - viewStart) / 2);
                          const center = (viewStart + viewEnd) / 2;
                          setViewStart(Math.max(0, center - span / 2));
                          setViewEnd(Math.min(renderedDuration, center + span / 2));
                        }}
                      />
                      <IconButton
                        label="Zoom out"
                        icon={<ZoomOut size={18} />}
                        onClick={() => {
                          const span = Math.min(
                            renderedDuration,
                            Math.max(0.05, (viewEnd - viewStart) * 2),
                          );
                          const center = (viewStart + viewEnd) / 2;
                          setViewStart(Math.max(0, center - span / 2));
                          setViewEnd(Math.min(renderedDuration, center + span / 2));
                        }}
                      />
                      <IconButton
                        label="Zoom to fit / reset zoom (0)"
                        icon={<Maximize2 size={18} />}
                        disabled={busy || renderedDuration <= 0}
                        onClick={() => {
                          setViewStart(0);
                          setViewEnd(Math.max(0.05, renderedDuration));
                        }}
                      />
                      <button
                        className="btn"
                        type="button"
                        title="Scroll the waveform left"
                        onClick={() => {
                          const span = viewEnd - viewStart;
                          setViewStart(Math.max(0, viewStart - span * 0.5));
                          setViewEnd(Math.min(renderedDuration, viewStart - span * 0.5 + span));
                        }}
                      >
                        Scroll left
                      </button>
                      <button
                        className="btn"
                        type="button"
                        title="Scroll the waveform right"
                        onClick={() => {
                          const span = viewEnd - viewStart;
                          const nextStart = Math.min(
                            Math.max(0, renderedDuration - span),
                            viewStart + span * 0.5,
                          );
                          setViewStart(nextStart);
                          setViewEnd(Math.min(renderedDuration, nextStart + span));
                        }}
                      >
                        Scroll right
                      </button>
                    </div>
                  </div>
                  <div className="row">
                    <span className="muted">
                      Selection {formatTime(selectionStart ?? 0)} –{" "}
                      {formatTime(selectionEnd ?? renderedDuration)}
                    </span>
                    <span className="muted">Space play/pause · Home/End skip · 0 zoom to fit</span>
                  </div>
                </>
              )}
            </section>

            <section className="card stack">
              <h2>Editing</h2>
              <div className="row" style={{ justifyContent: "flex-start", flexWrap: "wrap" }}>
                <button
                  className="btn"
                  type="button"
                  disabled={!hasSelection || selected.missing || busy}
                  onClick={() =>
                    void run(() =>
                      trimAudioClipToSelection(
                        selected.id,
                        selectionStart ?? 0,
                        selectionEnd ?? renderedDuration,
                      ),
                    )
                  }
                >
                  Trim to selection
                </button>
                <button
                  className="btn"
                  type="button"
                  disabled={!hasSelection || selected.missing || busy}
                  onClick={() =>
                    void run(() =>
                      cutAudioClipSelection(
                        selected.id,
                        selectionStart ?? 0,
                        selectionEnd ?? 0,
                      ),
                    )
                  }
                >
                  Cut / delete selection
                </button>
                <button
                  className="btn"
                  type="button"
                  disabled={selected.missing || busy}
                  onClick={() =>
                    void run(() => splitAudioClip(selected.id, playhead || renderedDuration / 2))
                  }
                >
                  Split clip
                </button>
                <button
                  className="btn"
                  type="button"
                  disabled={selected.missing || busy}
                  onClick={() => void applyRecipe(DEFAULT_EDIT_RECIPE)}
                >
                  Reset edits
                </button>
              </div>
              <div className="field">
                <label htmlFor="clip-gain">Volume ({gainDb.toFixed(1)} dB)</label>
                <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
                  <input
                    id="clip-gain"
                    type="range"
                    min={MIN_GAIN_DB}
                    max={SLIDER_MAX_GAIN_DB}
                    step={0.1}
                    value={Math.min(SLIDER_MAX_GAIN_DB, Math.max(MIN_GAIN_DB, gainDb))}
                    disabled={selected.missing}
                    onChange={(event) =>
                      previewRecipe({
                        ...draftRecipe,
                        gain: dbToGain(Number(event.target.value)),
                      })
                    }
                  />
                  <input
                    aria-label="Volume in decibels"
                    type="number"
                    min={MIN_GAIN_DB}
                    max={MAX_GAIN_DB}
                    step={0.1}
                    value={gainDraftDb}
                    disabled={selected.missing}
                    onChange={(event) => {
                      const next = Number(event.target.value);
                      setGainDraftDb(next);
                      if (Number.isFinite(next)) {
                        previewRecipe({
                          ...draftRecipe,
                          gain: dbToGain(clampGainDb(next)),
                        });
                      }
                    }}
                  />
                  <button
                    className="btn"
                    type="button"
                    disabled={selected.missing || busy}
                    onClick={() => void applyRecipe({ ...draftRecipe, gain: 1 })}
                  >
                    Reset
                  </button>
                  <button
                    className="btn"
                    type="button"
                    disabled={selected.missing || busy}
                    onClick={() => void run(() => normalizeAudioClipGain(selected.id))}
                  >
                    Peak normalize
                  </button>
                </div>
                {gainDb > WARN_GAIN_DB ? (
                  <div className="banner warn-banner" role="status">
                    Gain is above +12 dB. Output can distort, clip, and become extremely loud. Rendered
                    audio is hard-clipped to full scale.
                  </div>
                ) : null}
              </div>
              <div className="field">
                <label htmlFor="clip-fade-in">Fade-in ({draftRecipe.fadeInSeconds.toFixed(2)}s)</label>
                <input
                  id="clip-fade-in"
                  type="range"
                  min={0}
                  max={Math.max(0.1, selected.durationSeconds / 2)}
                  step={0.01}
                  value={draftRecipe.fadeInSeconds}
                  disabled={selected.missing}
                  onChange={(event) =>
                    setDraftRecipe({ ...draftRecipe, fadeInSeconds: Number(event.target.value) })
                  }
                  onMouseUp={(event) =>
                    void applyRecipe({
                      ...draftRecipe,
                      fadeInSeconds: Number((event.target as HTMLInputElement).value),
                    })
                  }
                />
              </div>
              <div className="field">
                <label htmlFor="clip-fade-out">
                  Fade-out ({draftRecipe.fadeOutSeconds.toFixed(2)}s)
                </label>
                <input
                  id="clip-fade-out"
                  type="range"
                  min={0}
                  max={Math.max(0.1, selected.durationSeconds / 2)}
                  step={0.01}
                  value={draftRecipe.fadeOutSeconds}
                  disabled={selected.missing}
                  onChange={(event) =>
                    setDraftRecipe({ ...draftRecipe, fadeOutSeconds: Number(event.target.value) })
                  }
                  onMouseUp={(event) =>
                    void applyRecipe({
                      ...draftRecipe,
                      fadeOutSeconds: Number((event.target as HTMLInputElement).value),
                    })
                  }
                />
              </div>
            </section>

            <section className="card stack">
              <h2>Speed, pitch, and timing</h2>
              <p className="muted">
                These adjustments stay non-destructive. Preview, save, export, and the soundboard all
                use the rendered result. Waveform duration follows the adjusted render.
              </p>
              <div className="field">
                <label htmlFor="clip-speed">Speed ({draftRecipe.speed.toFixed(2)}×)</label>
                <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
                  <input
                    id="clip-speed"
                    type="range"
                    min={0.5}
                    max={2}
                    step={0.01}
                    value={draftRecipe.speed}
                    disabled={selected.missing}
                    onChange={(event) =>
                      previewRecipe({ ...draftRecipe, speed: Number(event.target.value) })
                    }
                  />
                  <input
                    aria-label="Speed multiplier"
                    type="number"
                    min={0.5}
                    max={2}
                    step={0.01}
                    value={draftRecipe.speed}
                    disabled={selected.missing}
                    onChange={(event) =>
                      previewRecipe({ ...draftRecipe, speed: Number(event.target.value) })
                    }
                  />
                  <button
                    className="btn"
                    type="button"
                    disabled={selected.missing || busy}
                    onClick={() => void applyRecipe({ ...draftRecipe, speed: 1 })}
                  >
                    Reset
                  </button>
                </div>
              </div>
              <div className="row">
                <div>
                  <strong>Preserve pitch</strong>
                  <div className="muted">
                    On: time-stretch without changing pitch. Off: varispeed, so pitch follows speed.
                  </div>
                </div>
                <label className="row" style={{ gap: 8 }}>
                  <input
                    type="checkbox"
                    checked={draftRecipe.preservePitch}
                    disabled={selected.missing}
                    onChange={(event) =>
                      void applyRecipe({ ...draftRecipe, preservePitch: event.target.checked })
                    }
                  />
                  Preserve pitch
                </label>
              </div>
              <div className="field">
                <label htmlFor="clip-pitch">
                  Pitch ({draftRecipe.pitchSemitones.toFixed(0)} st, {draftRecipe.pitchCents.toFixed(0)}{" "}
                  cents)
                </label>
                <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
                  <input
                    id="clip-pitch"
                    type="range"
                    min={-12}
                    max={12}
                    step={1}
                    value={draftRecipe.pitchSemitones}
                    disabled={selected.missing}
                    onChange={(event) =>
                      previewRecipe({
                        ...draftRecipe,
                        pitchSemitones: Number(event.target.value),
                      })
                    }
                  />
                  <input
                    aria-label="Pitch semitones"
                    type="number"
                    min={-12}
                    max={12}
                    step={1}
                    value={draftRecipe.pitchSemitones}
                    disabled={selected.missing}
                    onChange={(event) =>
                      previewRecipe({
                        ...draftRecipe,
                        pitchSemitones: Number(event.target.value),
                      })
                    }
                  />
                  <input
                    aria-label="Pitch cents"
                    type="number"
                    min={-100}
                    max={100}
                    step={1}
                    value={draftRecipe.pitchCents}
                    disabled={selected.missing}
                    onChange={(event) =>
                      previewRecipe({ ...draftRecipe, pitchCents: Number(event.target.value) })
                    }
                  />
                  <button
                    className="btn"
                    type="button"
                    disabled={selected.missing || busy}
                    onClick={() =>
                      void applyRecipe({ ...draftRecipe, pitchSemitones: 0, pitchCents: 0 })
                    }
                  >
                    Reset
                  </button>
                </div>
              </div>
              <p className="muted">Rendered duration {renderedDuration.toFixed(2)}s</p>
            </section>

            <ClipMetaForm
              clip={selected}
              categories={state?.categories ?? []}
              newCategory={newCategory}
              busy={busy}
              onNewCategory={setNewCategory}
              onSaveMeta={(fields) => void run(() => updateAudioClipMeta(selected.id, fields))}
              onSave={() => void run(() => saveAudioClip(selected.id))}
              onSaveAs={(name) => void run(() => saveAudioClipAs(selected.id, name))}
              onDelete={() => void run(() => deleteAudioClip(selected.id))}
              onExport={(format) =>
                void exportAudioClip(selected.id, format)
                  .then((path) => setNotice(`Exported ${path}.`))
                  .catch((err: unknown) =>
                    setError(err instanceof Error ? err.message : String(err)),
                  )
              }
              soundboardPages={soundboardPages}
              soundboardPageId={soundboardPageId}
              onSoundboardPage={setSoundboardPageId}
              onAddToSoundboard={() =>
                void addClipToSoundboard(selected.id, soundboardPageId || undefined)
                  .then((board) => {
                    setSoundboardPages(board.pages);
                    setNotice(`Added ${selected.name} to the soundboard.`);
                  })
                  .catch((err: unknown) =>
                    setError(err instanceof Error ? err.message : String(err)),
                  )
              }
            />
          </>
        )}
      </section>
    </div>
  );
}

function ClipMetaForm({
  clip,
  categories,
  newCategory,
  busy,
  onNewCategory,
  onSaveMeta,
  onSave,
  onSaveAs,
  onDelete,
  onExport,
  soundboardPages,
  soundboardPageId,
  onSoundboardPage,
  onAddToSoundboard,
}: {
  clip: ClipRecord;
  categories: string[];
  newCategory: string;
  busy: boolean;
  onNewCategory: (value: string) => void;
  onSaveMeta: (fields: { name?: string; description?: string; category?: string }) => void;
  onSave: () => void;
  onSaveAs: (name: string) => void;
  onDelete: () => void;
  onExport: (format: "wav" | "ogg") => void;
  soundboardPages: SoundboardPage[];
  soundboardPageId: string;
  onSoundboardPage: (pageId: string) => void;
  onAddToSoundboard: () => void;
}) {
  const [name, setName] = useState(clip.name);
  const [description, setDescription] = useState(clip.description);
  const [category, setCategory] = useState(clip.category);

  useEffect(() => {
    setName(clip.name);
    setDescription(clip.description);
    setCategory(clip.category);
  }, [clip]);

  return (
    <section className="card stack">
      <h2>Clip management</h2>
      <div className="field">
        <label htmlFor="clip-name">Name</label>
        <input id="clip-name" value={name} onChange={(event) => setName(event.target.value)} />
      </div>
      <div className="field">
        <label htmlFor="clip-description">Description</label>
        <textarea
          id="clip-description"
          value={description}
          onChange={(event) => setDescription(event.target.value)}
        />
      </div>
      <div className="field">
        <label htmlFor="clip-category">Category</label>
        <select
          id="clip-category"
          value={category}
          onChange={(event) => setCategory(event.target.value)}
        >
          <option value="">Uncategorized</option>
          {categories.map((entry) => (
            <option key={entry} value={entry}>
              {entry}
            </option>
          ))}
          {category && !categories.includes(category) ? (
            <option value={category}>{category}</option>
          ) : null}
        </select>
      </div>
      <div className="field">
        <label htmlFor="clip-new-category">Create category</label>
        <div className="row" style={{ justifyContent: "flex-start" }}>
          <input
            id="clip-new-category"
            value={newCategory}
            onChange={(event) => onNewCategory(event.target.value)}
          />
          <button
            className="btn"
            type="button"
            disabled={!newCategory.trim()}
            onClick={() => {
              setCategory(newCategory.trim());
              onSaveMeta({ category: newCategory.trim() });
              onNewCategory("");
            }}
          >
            Add category
          </button>
        </div>
      </div>
      <div className="row" style={{ justifyContent: "flex-start", flexWrap: "wrap" }}>
        <button
          className="btn"
          type="button"
          disabled={busy}
          onClick={() => onSaveMeta({ name, description, category })}
        >
          Rename / update details
        </button>
        <button className="btn primary" type="button" disabled={busy || clip.missing} onClick={onSave}>
          Save
        </button>
        <button
          className="btn"
          type="button"
          disabled={busy || clip.missing}
          onClick={() => onSaveAs(`${clip.name} copy`)}
        >
          Save as new clip
        </button>
        <button className="btn" type="button" disabled={busy} onClick={onDelete}>
          Delete clip
        </button>
        <button
          className="btn"
          type="button"
          disabled={busy || clip.missing}
          onClick={() => onExport("wav")}
        >
          Export WAV
        </button>
        <button
          className="btn"
          type="button"
          disabled={busy || clip.missing}
          onClick={() => onExport("ogg")}
        >
          Export OGG
        </button>
      </div>
      <div className="row" style={{ justifyContent: "flex-start", flexWrap: "wrap", gap: 8 }}>
        <label htmlFor="clip-soundboard-page">Add to Soundboard</label>
        <select
          id="clip-soundboard-page"
          value={soundboardPageId}
          onChange={(event) => onSoundboardPage(event.target.value)}
        >
          {soundboardPages.map((page) => (
            <option key={page.id} value={page.id}>
              {page.name}
            </option>
          ))}
        </select>
        <button
          className="btn primary"
          type="button"
          disabled={busy || clip.missing}
          onClick={onAddToSoundboard}
        >
          Add to Soundboard
        </button>
      </div>
    </section>
  );
}
