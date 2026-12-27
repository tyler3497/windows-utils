import { updateStatusLabel, updateStatusMessage } from "../components/UpdateBanner";
import type { Diagnostics, UpdateCheckResult } from "../types";

interface AboutProps {
  diagnostics: Diagnostics | null;
  updateStatus: UpdateCheckResult | null;
  checkingUpdates: boolean;
  onCheckUpdates: () => void;
}

export function About({
  diagnostics,
  updateStatus,
  checkingUpdates,
  onCheckUpdates,
}: AboutProps) {
  return (
    <div className="stack">
      <div className="page-header">
        <h1>About</h1>
        <p>Version, architecture, and update check.</p>
      </div>

      <section className="card stack">
        <h2>{diagnostics?.appName ?? "Windows Utils"}</h2>
        <p>
          Version <strong>{diagnostics?.appVersion ?? "0.1.0"}</strong>
        </p>
        <p className="muted">
          A modular Windows 10/11 utility hub. The Tauri host stays thin; feature work lives in
          isolated Rust crates that register through a shared module API.
        </p>
      </section>

      <section className="card stack">
        <h2>Architecture</h2>
        <p className="muted">
          Modules implement <code>UtilityModule</code> and depend only on <code>module-api</code>{" "}
          plus shared service traits. Settings persist in SQLite under the OS app data directory
          so application updates never overwrite user data.
        </p>
        {diagnostics ? (
          <ul className="muted">
            <li>Database: {diagnostics.databasePath}</li>
            <li>Schema version: {diagnostics.schemaVersion}</li>
            <li>Audio backend: {diagnostics.audioBackend}</li>
            <li>YouTube router: {diagnostics.youtubeRouterBackend}</li>
            <li>Registered modules: {diagnostics.modules.map((module) => module.name).join(", ")}</li>
          </ul>
        ) : null}
      </section>

      <section className="card stack">
        <div className="row">
          <h2>Updates</h2>
          <span className="pill">{updateStatusLabel(updateStatus)}</span>
        </div>
        <p className="muted">{updateStatusMessage(updateStatus)}</p>
        <div>
          <button className="btn" type="button" onClick={onCheckUpdates} disabled={checkingUpdates}>
            {checkingUpdates ? "Checking…" : "Check for updates"}
          </button>
        </div>
      </section>
    </div>
  );
}
