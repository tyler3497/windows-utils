import type { HealthStatus, ModuleInfo } from "../types";

interface DashboardProps {
  modules: ModuleInfo[];
  health: HealthStatus | null;
  onOpenModule: (id: string) => void;
}

export function Dashboard({ modules, health, onOpenModule }: DashboardProps) {
  return (
    <div className="stack">
      <div className="page-header">
        <h1>Dashboard</h1>
        <p>Registered modules, hub status, and update readiness.</p>
      </div>

      <div className="card-grid">
        <section className="card">
          <div className="row">
            <h2>App status</h2>
            <span className={`pill ${health?.ok ? "ok" : "warn"}`}>
              {health?.ok ? "Healthy" : "Attention"}
            </span>
          </div>
          <p className="muted">
            {health
              ? `${health.moduleCount} modules · database ${health.databaseOk ? "ready" : "unavailable"}`
              : "Checking hub health…"}
          </p>
        </section>

        <section className="card">
          <div className="row">
            <h2>Updates</h2>
            <span className="pill">Phase 4</span>
          </div>
          <p className="muted">
            GitHub Releases checking is not wired yet. Preferences are already stored in Settings.
          </p>
        </section>
      </div>

      <div>
        <h2 style={{ fontSize: 16, marginBottom: 12 }}>Modules</h2>
        <div className="card-grid">
          {modules.map((module) => (
            <section className="card stack" key={module.id}>
              <div className="row">
                <h3>{module.name}</h3>
                <span className={`pill ${module.initialized ? "ok" : "warn"}`}>
                  {module.initialized ? "Ready" : "Unavailable"}
                </span>
              </div>
              <p className="muted">{module.description}</p>
              {module.error ? <p style={{ color: "var(--danger)" }}>{module.error}</p> : null}
              <div>
                <button className="btn" type="button" onClick={() => onOpenModule(module.id)}>
                  Open
                </button>
              </div>
            </section>
          ))}
        </div>
      </div>
    </div>
  );
}
