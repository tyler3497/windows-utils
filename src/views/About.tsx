import type { Diagnostics } from "../types";

interface AboutProps {
  diagnostics: Diagnostics | null;
}

export function About({ diagnostics }: AboutProps) {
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
          <span className="pill">Phase 4</span>
        </div>
        <p className="muted">
          Update checks will use GitHub Releases. This button is present so the About view is ready
          for that work.
        </p>
        <div>
          <button className="btn" type="button" disabled>
            Check for updates
          </button>
        </div>
      </section>
    </div>
  );
}
