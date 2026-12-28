export const MIN_GAIN_DB = -60;
export const MAX_GAIN_DB = 1000;
export const WARN_GAIN_DB = 12;
export const SLIDER_MAX_GAIN_DB = 24;
export const MIN_BUFFER_SECONDS = 5;
export const MAX_BUFFER_SECONDS = 300;
export const BUFFER_WARN_BYTES = 60 * 1024 * 1024;
export const BUFFER_BYTES_PER_SECOND = 384_000;
export const MAX_SOUNDBOARD_VOLUME = 5;

export function dbToGain(db: number): number {
  if (!Number.isFinite(db) || db <= MIN_GAIN_DB) {
    return 0;
  }
  return 10 ** (Math.min(MAX_GAIN_DB, db) / 20);
}

export function gainToDb(gain: number): number {
  if (!Number.isFinite(gain) || gain <= 1e-12) {
    return MIN_GAIN_DB;
  }
  return Math.min(MAX_GAIN_DB, Math.max(MIN_GAIN_DB, 20 * Math.log10(gain)));
}

export function clampGainDb(db: number): number {
  if (!Number.isFinite(db)) {
    return 0;
  }
  return Math.min(MAX_GAIN_DB, Math.max(MIN_GAIN_DB, db));
}

export function formatMmSs(totalSeconds: number): string {
  const clamped = Math.max(0, Math.round(totalSeconds));
  const minutes = Math.floor(clamped / 60);
  const seconds = clamped % 60;
  return `${minutes}:${seconds.toString().padStart(2, "0")}`;
}

export function bufferMemoryBytes(seconds: number): number {
  return Math.max(0, seconds) * BUFFER_BYTES_PER_SECOND;
}

export function formatMemory(bytes: number): string {
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(bytes >= 10 * 1024 * 1024 ? 0 : 1)} MB`;
  }
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

export function clampBufferSeconds(seconds: number): number {
  if (!Number.isFinite(seconds)) {
    return 10;
  }
  return Math.min(MAX_BUFFER_SECONDS, Math.max(MIN_BUFFER_SECONDS, Math.round(seconds)));
}
