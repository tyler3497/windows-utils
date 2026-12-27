import type { UpdateCheckResult, UpdateProgress } from "../types";

interface UpdateBannerProps {
  status: UpdateCheckResult | null;
  progress: UpdateProgress | null;
  installing: boolean;
  onInstall: () => void;
  onDismiss: () => void;
}

export function UpdateBanner({
  status,
  progress,
  installing,
  onInstall,
  onDismiss,
}: UpdateBannerProps) {
  if (!status || status.status !== "updateAvailable") {
    return null;
  }

  const notes = summarizeNotes(status.notes);
  const percent = progress?.percent ?? (installing ? 0 : null);

  return (
    <div className="banner update-banner" role="status">
      <div className="row">
        <div>
          <strong>Update available: {status.version}</strong>
          <div className="muted">
            Windows Utils {status.currentVersion} can update to {status.version}
            {status.date ? ` · ${formatDate(status.date)}` : ""}.
          </div>
        </div>
        <button className="btn" type="button" onClick={onDismiss} disabled={installing}>
          Later
        </button>
      </div>
      {notes ? <p className="muted">{notes}</p> : null}
      {installing || progress ? (
        <div className="update-progress">
          <div
            className="update-progress-track"
            role="progressbar"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={percent != null ? Math.round(percent) : undefined}
            aria-label="Update download progress"
          >
            <div
              className="update-progress-fill"
              style={{ width: `${Math.max(4, percent ?? 8)}%` }}
            />
          </div>
          <div className="muted">
            {progress?.message ??
              (percent != null ? `Downloading… ${Math.round(percent)}%` : "Downloading update…")}
          </div>
        </div>
      ) : null}
      <div>
        <button className="btn primary" type="button" onClick={onInstall} disabled={installing}>
          {installing ? "Installing…" : "Install & Restart"}
        </button>
      </div>
    </div>
  );
}

export function updateStatusLabel(status: UpdateCheckResult | null): string {
  if (!status) {
    return "Not checked yet";
  }
  switch (status.status) {
    case "upToDate":
      return "Up to date";
    case "updateAvailable":
      return `Update ${status.version}`;
    case "unconfigured":
      return "Waiting for first release";
    case "error":
      return status.offline ? "Offline" : "Check failed";
  }
}

export function updateStatusMessage(status: UpdateCheckResult | null): string {
  if (!status) {
    return "Check GitHub Releases for a signed update when you are ready.";
  }
  switch (status.status) {
    case "upToDate":
      return status.message;
    case "updateAvailable":
      return `Version ${status.version} is ready to install from GitHub Releases.`;
    case "unconfigured":
      return status.reason;
    case "error":
      return status.message;
  }
}

function summarizeNotes(notes: string | null): string | null {
  if (!notes) {
    return null;
  }
  const compact = notes.replace(/\s+/g, " ").trim();
  if (compact.length <= 220) {
    return compact;
  }
  return `${compact.slice(0, 217)}…`;
}

function formatDate(value: string): string {
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) {
    return value;
  }
  return parsed.toLocaleDateString();
}
