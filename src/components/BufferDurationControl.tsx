import {
  BUFFER_WARN_BYTES,
  bufferMemoryBytes,
  clampBufferSeconds,
  formatMemory,
  formatMmSs,
  MAX_BUFFER_SECONDS,
  MIN_BUFFER_SECONDS,
} from "../lib/audioMath";

const PRESETS = [
  { seconds: 10, label: "10s" },
  { seconds: 30, label: "30s" },
  { seconds: 60, label: "1m" },
  { seconds: 120, label: "2m" },
  { seconds: 300, label: "5m" },
];

interface BufferDurationControlProps {
  id: string;
  seconds: number;
  disabled?: boolean;
  onChange: (seconds: number) => void;
  onCommit: (seconds: number) => void;
}

export function BufferDurationControl({
  id,
  seconds,
  disabled = false,
  onChange,
  onCommit,
}: BufferDurationControlProps) {
  const value = clampBufferSeconds(seconds);
  const bytes = bufferMemoryBytes(value);
  const warn = bytes > BUFFER_WARN_BYTES;

  return (
    <div className="stack" style={{ gap: 10 }}>
      <div className="field">
        <label htmlFor={id}>Buffer duration ({formatMmSs(value)})</label>
        <input
          id={id}
          type="range"
          min={MIN_BUFFER_SECONDS}
          max={MAX_BUFFER_SECONDS}
          step={1}
          value={value}
          disabled={disabled}
          onChange={(event) => onChange(Number(event.target.value))}
          onMouseUp={(event) => onCommit(Number((event.target as HTMLInputElement).value))}
          onKeyUp={(event) => onCommit(Number((event.target as HTMLInputElement).value))}
        />
      </div>
      <div className="mode-pills">
        {PRESETS.map((preset) => (
          <button
            key={preset.seconds}
            className={`btn ${value === preset.seconds ? "primary" : ""}`}
            type="button"
            disabled={disabled}
            title={`Set replay buffer to ${preset.label}`}
            onClick={() => {
              onChange(preset.seconds);
              onCommit(preset.seconds);
            }}
          >
            {preset.label}
          </button>
        ))}
      </div>
      <p className="muted">
        Estimated memory {formatMemory(bytes)} at 48 kHz stereo. Range is 5 seconds to 5 minutes.
      </p>
      {warn ? (
        <div className="banner warn-banner" role="status">
          This buffer uses more than 60 MB of memory. Longer windows keep more audio ready to save,
          and they also use more RAM while capture is running.
        </div>
      ) : null}
    </div>
  );
}
