import { useCallback, useEffect, useMemo, useState } from "react";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { NavRail } from "./components/NavRail";
import { UpdateBanner } from "./components/UpdateBanner";
import {
  checkForUpdates,
  getDiagnostics,
  getHealth,
  getModuleCatalog,
  getSettings,
  getUpdateStatus,
  installUpdate,
  recordRecentModule,
  subscribeAudioStudioOpenEditor,
  subscribeUpdateProgress,
  subscribeUpdateStatus,
  toggleFavoriteModule,
  updateSettings,
} from "./lib/ipc";
import { subscribeSafely } from "./lib/subscribe";
import { applyTheme, subscribeSystemTheme } from "./lib/theme";
import { getModuleView } from "./modules/registry";
import { YoutubePlayerView } from "./modules/youtube-player/YoutubePlayerView";
import type {
  AppRoute,
  AppSettings,
  Diagnostics,
  HealthStatus,
  ModuleCatalog,
  UpdateCheckResult,
  UpdateProgress,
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
  const [updateStatus, setUpdateStatus] = useState<UpdateCheckResult | null>(null);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgress | null>(null);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [bannerDismissed, setBannerDismissed] = useState(false);
  const [youtubeMounted, setYoutubeMounted] = useState(false);
  const youtubeActive = route === "module:youtube-player";

  const refresh = useCallback(async () => {
    try {
      const [nextCatalog, nextSettings, nextHealth, nextDiagnostics] = await Promise.all([
        getModuleCatalog(),
        getSettings(),
        getHealth(),
        getDiagnostics(),
      ]);
      setCatalog(nextCatalog);
      setSettings({
        ...DEFAULT_SETTINGS,
        ...nextSettings,
        updates: { ...DEFAULT_SETTINGS.updates, ...nextSettings.updates },
        favoriteModules: nextSettings.favoriteModules ?? [],
        recentModules: nextSettings.recentModules ?? [],
      });
      setHealth(nextHealth);
      setDiagnostics(nextDiagnostics);
      applyTheme(nextSettings.theme);
      setLoadError(null);
    } catch (err) {
      setLoadError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  const runUpdateCheck = useCallback(async (autoInstall: boolean) => {
    setCheckingUpdates(true);
    setBannerDismissed(false);
    try {
      const status = await checkForUpdates();
      setUpdateStatus(status);
      if (autoInstall && status.status === "updateAvailable") {
        setInstallingUpdate(true);
        try {
          await installUpdate();
        } catch (err) {
          setUpdateStatus({
            status: "error",
            message: err instanceof Error ? err.message : String(err),
            offline: false,
          });
        } finally {
          setInstallingUpdate(false);
        }
      }
    } catch (err) {
      setUpdateStatus({
        status: "error",
        message: err instanceof Error ? err.message : String(err),
        offline: false,
      });
    } finally {
      setCheckingUpdates(false);
    }
  }, []);

  const navigate = useCallback((next: AppRoute) => {
    setRoute(next);
    if (next.startsWith("module:")) {
      const moduleId = next.slice("module:".length);
      void recordRecentModule(moduleId)
        .then(setSettings)
        .catch(() => undefined);
    }
  }, []);

  const toggleFavorite = useCallback(async (moduleId: string) => {
    try {
      setSettings(await toggleFavoriteModule(moduleId));
    } catch (err) {
      setLoadError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    return subscribeSafely(subscribeAudioStudioOpenEditor, () => {
      navigate("module:audio-studio");
    });
  }, [navigate]);

  useEffect(() => {
    if (youtubeActive) {
      setYoutubeMounted(true);
    }
  }, [youtubeActive]);

  useEffect(() => {
    applyTheme(settings.theme);
    if (settings.theme !== "system") {
      return undefined;
    }
    return subscribeSystemTheme(() => applyTheme("system"));
  }, [settings.theme]);

  useEffect(() => {
    const unlistenStatus = subscribeSafely(subscribeUpdateStatus, (status) => {
      setUpdateStatus(status);
      if (status.status === "updateAvailable") {
        setBannerDismissed(false);
      }
    });
    const unlistenProgress = subscribeSafely(subscribeUpdateProgress, (progress) => {
      setUpdateProgress(progress);
      if (progress.phase === "error") {
        setInstallingUpdate(false);
      }
      if (progress.phase === "started" || progress.phase === "downloading") {
        setInstallingUpdate(true);
      }
    });
    return () => {
      unlistenStatus();
      unlistenProgress();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    void getUpdateStatus().then((status) => {
      if (!cancelled && status) {
        setUpdateStatus(status);
      }
    });
    return () => {
      cancelled = true;
    };
  }, []);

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

  async function handleInstall() {
    setInstallingUpdate(true);
    try {
      await installUpdate();
    } catch (err) {
      setUpdateStatus({
        status: "error",
        message: err instanceof Error ? err.message : String(err),
        offline: false,
      });
      setInstallingUpdate(false);
    }
  }

  return (
    <div className="app-shell">
      <a className="skip-link" href="#main-content">
        Skip to content
      </a>
      <NavRail
        route={route}
        modules={catalog.modules}
        favoriteIds={settings.favoriteModules}
        onNavigate={navigate}
      />
      <main className="main-pane" id="main-content" tabIndex={-1}>
        {loadError ? (
          <div className="error-panel" role="alert">
            <h2>Unable to load the hub</h2>
            <p>{loadError}</p>
            <button className="btn primary" type="button" onClick={() => void refresh()}>
              Retry
            </button>
          </div>
        ) : null}

        {!bannerDismissed ? (
          <UpdateBanner
            status={updateStatus}
            progress={updateProgress}
            installing={installingUpdate}
            onInstall={() => void handleInstall()}
            onDismiss={() => setBannerDismissed(true)}
          />
        ) : null}

        {route === "dashboard" ? (
          <ErrorBoundary title="Dashboard failed to render">
            <Dashboard
              modules={catalog.modules}
              health={health}
              settings={settings}
              updateStatus={updateStatus}
              checkingUpdates={checkingUpdates}
              onCheckUpdates={() => void runUpdateCheck(settings.updates.autoDownload)}
              onOpenModule={(id) => navigate(`module:${id}`)}
              onToggleFavorite={(id) => void toggleFavorite(id)}
            />
          </ErrorBoundary>
        ) : null}

        {route === "settings" ? (
          <ErrorBoundary title="Settings failed to render">
            <Settings
              settings={settings}
              modules={catalog.modules}
              schemas={catalog.schemas}
              onSave={saveSettings}
            />
          </ErrorBoundary>
        ) : null}

        {route === "about" ? (
          <ErrorBoundary title="About failed to render">
            <About
              diagnostics={diagnostics}
              updateStatus={updateStatus}
              checkingUpdates={checkingUpdates}
              onCheckUpdates={() => void runUpdateCheck(settings.updates.autoDownload)}
            />
          </ErrorBoundary>
        ) : null}

        {youtubeMounted || youtubeActive ? (
          <div
            className={youtubeActive ? undefined : "module-keepalive-hidden"}
            aria-hidden={!youtubeActive}
            ref={(node) => {
              if (!node) {
                return;
              }
              if (youtubeActive) {
                node.removeAttribute("inert");
              } else {
                node.setAttribute("inert", "");
              }
            }}
          >
            <ErrorBoundary title="YouTube Player failed to render">
              <YoutubePlayerView moduleId="youtube-player" />
            </ErrorBoundary>
          </div>
        ) : null}

        {moduleId && moduleId !== "youtube-player" ? (
          <ErrorBoundary
            key={moduleId}
            title={`${activeModule?.name ?? "Module"} failed to render`}
          >
            {ModuleView ? (
              <ModuleView moduleId={moduleId} />
            ) : (
              <div className="card empty-state">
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
