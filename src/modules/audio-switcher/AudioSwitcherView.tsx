import type { ModuleViewProps } from "../registry";

export function AudioSwitcherView({ moduleId }: ModuleViewProps) {
  return (
    <div className="stack">
      <div className="page-header">
        <h1>Audio Switcher</h1>
        <p>Toggle the default playback device between two outputs.</p>
      </div>

      <div className="banner">
        Hardware device switching, default-device changes, and the global shortcut are scheduled
        for Phase 2. This view is registered as <code>{moduleId}</code> and currently shows the
        module shell only.
      </div>

      <div className="card-grid">
        <section className="card">
          <h2>Device A</h2>
          <p className="muted">Not configured. Device enumeration arrives with Core Audio.</p>
        </section>
        <section className="card">
          <h2>Device B</h2>
          <p className="muted">Not configured. Device enumeration arrives with Core Audio.</p>
        </section>
        <section className="card">
          <h2>Fallback</h2>
          <p className="muted">Used when a preferred device is unavailable.</p>
        </section>
      </div>

      <section className="card">
        <h2>Shortcut</h2>
        <p className="muted">Default shortcut: Ctrl+Alt+A. Registration is a Phase 2 task.</p>
        <button className="btn" type="button" disabled>
          Switch devices
        </button>
      </section>
    </div>
  );
}
