import { useCallback, useEffect, useMemo, useState } from "react";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { NavRail } from "./components/NavRail";
import {
  getDiagnostics,
  getHealth,
  getModuleCatalog,
  getSettings,
  updateSettings,
} from "./lib/ipc";
import { applyTheme, subscribeSystemTheme } from "./lib/theme";
import { getModuleView } from "./modules/registry";
import type {
  AppRoute,
  AppSettings,
  Diagnostics,
  HealthStatus,
  ModuleCatalog,
} from "./types";
import { DEFAULT_SETTINGS } from "./types";
import { About } from "./views/About";
import { Dashboard } from "./views/Dashboard";
import { Settings } from "./views/Settings";

export default function App() {
  const [route, setRoute] = useState<AppRoute>("dashboard");
  const [catalog, setCatalog] = useState<ModuleCatalog>({ modules: [], schemas: {} });
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [health, setHealth] = useState<HealthStatus | null>(null);
  const [diagnostics, setDiagnostics] = useState<Diagnostics | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const [nextCatalog, nextSettings, nextHealth, nextDiagnostics] = await Promise.all([
        getModuleCatalog(),
        getSettings(),
        getHealth(),
        getDiagnostics(),
      ]);
      setCatalog(nextCatalog);
      setSettings(nextSettings);
      setHealth(nextHealth);
      setDiagnostics(nextDiagnostics);
      applyTheme(nextSettings.theme);
      setLoadError(null);
    } catch (err) {
      setLoadError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    applyTheme(settings.theme);
    if (settings.theme !== "system") {
      return undefined;
    }
    return subscribeSystemTheme(() => applyTheme("system"));
  }, [settings.theme]);

  const moduleId = route.startsWith("module:") ? route.slice("module:".length) : null;
  const ModuleView = moduleId ? getModuleView(moduleId) : undefined;
  const activeModule = useMemo(
    () => catalog.modules.find((module) => module.id === moduleId),
    [catalog.modules, moduleId],
  );

  async function saveSettings(next: AppSettings) {
    const saved = await updateSettings(next);
    setSettings(saved);
    applyTheme(saved.theme);
  }

  return (
    <div className="app-shell">
      <NavRail route={route} modules={catalog.modules} onNavigate={setRoute} />
      <main className="main-pane">
        {loadError ? (
          <div className="error-panel">
            <h2>Unable to load the hub</h2>
            <p>{loadError}</p>
            <button className="btn" type="button" onClick={() => void refresh()}>
              Retry
            </button>
          </div>
        ) : null}

        {route === "dashboard" ? (
          <Dashboard
            modules={catalog.modules}
            health={health}
            onOpenModule={(id) => setRoute(`module:${id}`)}
          />
        ) : null}

        {route === "settings" ? (
          <Settings
            settings={settings}
            modules={catalog.modules}
            schemas={catalog.schemas}
            onSave={saveSettings}
          />
        ) : null}

        {route === "about" ? <About diagnostics={diagnostics} /> : null}

        {moduleId ? (
          <ErrorBoundary title={`${activeModule?.name ?? "Module"} failed to render`}>
            {ModuleView ? (
              <ModuleView moduleId={moduleId} />
            ) : (
              <div className="card">
                <h2>{activeModule?.name ?? moduleId}</h2>
                <p className="muted">
                  This module is registered in the host, and the frontend does not have a view for
                  it yet.
                </p>
              </div>
            )}
          </ErrorBoundary>
        ) : null}
      </main>
    </div>
  );
}
