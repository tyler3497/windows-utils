import { useCallback, useEffect, useMemo, useState } from "react";
import { Star } from "lucide-react";
import { EmptyState } from "../components/EmptyState";
import { moduleIcon } from "../components/NavRail";
import { updateStatusLabel, updateStatusMessage } from "../components/UpdateBanner";
import {
  getAudioSwitcherState,
  subscribeAudioSwitcher,
  toggleAudioOutput,
} from "../lib/ipc";
import { subscribeSafely } from "../lib/subscribe";
import type {
  AppSettings,
  AudioSwitcherState,
  HealthStatus,
  ModuleInfo,
  UpdateCheckResult,
} from "../types";

interface DashboardProps {
  modules: ModuleInfo[];
  health: HealthStatus | null;
  settings: AppSettings;
  updateStatus: UpdateCheckResult | null;
  checkingUpdates: boolean;
  onCheckUpdates: () => void;
  onOpenModule: (id: string) => void;
  onToggleFavorite: (id: string) => void;
}

export function Dashboard({
  modules,
  health,
  settings,
  updateStatus,
  checkingUpdates,
  onCheckUpdates,
  onOpenModule,
  onToggleFavorite,
}: DashboardProps) {
  const [audio, setAudio] = useState<AudioSwitcherState | null>(null);
  const [audioError, setAudioError] = useState<string | null>(null);
  const [switching, setSwitching] = useState(false);

  const refreshAudio = useCallback(async () => {
    try {
      setAudio(await getAudioSwitcherState());
      setAudioError(null);
    } catch (err) {
      setAudioError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void refreshAudio();
    return subscribeSafely(subscribeAudioSwitcher, () => {
      void refreshAudio();
    });
  }, [refreshAudio]);

  async function quickSwitch() {
    setSwitching(true);
    try {
      setAudio(await toggleAudioOutput());
      setAudioError(null);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      try {
        setAudio(await getAudioSwitcherState());
      } catch {
        // Keep the original switch error if the refresh also fails.
      }
      setAudioError(message);
    } finally {
      setSwitching(false);
    }
  }

  const modulesById = useMemo(() => {
    return new Map(modules.map((module) => [module.id, module]));
  }, [modules]);

  const favoriteModules = settings.favoriteModules
    .map((id) => modulesById.get(id))
    .filter((module): module is ModuleInfo => Boolean(module));
  const recentModules = settings.recentModules
    .map((id) => modulesById.get(id))
    .filter((module): module is ModuleInfo => Boolean(module));

  const audioModule = modulesById.get("audio-switcher");
  const pillClass =
    updateStatus?.status === "upToDate" || updateStatus?.status === "updateAvailable"
      ? "ok"
      : updateStatus?.status === "error"
        ? "warn"
        : "";

  return (
    <div className="stack">
      <div className="page-header">
        <h1>Dashboard</h1>
        <p>Favorites, recent tools, audio quick switch, and hub status.</p>
      </div>

      <div className="card-grid">
        <section className="card">
          <div className="row">
            <h2>App status</h2>
            <span className={`pill ${health?.ok ? "ok" : "warn"}`}>
              {health?.ok ? "Healthy" : health ? "Attention" : "Checking"}
            </span>
          </div>
          <p className="muted">
            {health
              ? `${health.moduleCount} modules · database ${health.databaseOk ? "ready" : "unavailable"}${
                  health.failedModules > 0 ? ` · ${health.failedModules} module issue(s)` : ""
                }`
              : "Checking hub health…"}
          </p>
        </section>

        <section className="card stack">
          <div className="row">
            <h2>Updates</h2>
            <span className={`pill ${pillClass}`}>{updateStatusLabel(updateStatus)}</span>
          </div>
          <p className="muted">{updateStatusMessage(updateStatus)}</p>
          {updateStatus?.status === "error" && updateStatus.offline ? (
            <p className="muted">Reconnect to the network, then check again. The hub keeps running offline.</p>
          ) : null}
          <div>
            <button className="btn" type="button" onClick={onCheckUpdates} disabled={checkingUpdates}>
              {checkingUpdates ? "Checking…" : "Check for updates"}
            </button>
          </div>
        </section>
      </div>

      {audioModule ? (
        <section className="card stack">
          <div className="row">
            <div>
              <h2>Audio Switcher</h2>
              <p className="muted">
                Active output: {audio?.currentDevice?.name ?? (audioError ? "Unavailable" : "Checking devices…")}
              </p>
            </div>
            <span className={`pill ${audioModule.initialized ? "ok" : "warn"}`}>
              {audioModule.initialized ? "Ready" : "Unavailable"}
            </span>
          </div>
          {audioError ? (
            <div className="error-panel" role="alert">
              <p>{audioError}</p>
              <button className="btn" type="button" onClick={() => void refreshAudio()}>
                Retry
              </button>
            </div>
          ) : null}
          {audio && audio.devices.length === 0 ? (
            <EmptyState
              title="No playback devices"
              description="Connect speakers, headphones, or a DAC, then retry. The switcher updates automatically when Windows reports a new device."
              actionLabel="Refresh devices"
              onAction={() => void refreshAudio()}
            />
          ) : (
            <div className="row">
              <button
                className="btn primary"
                type="button"
                disabled={switching || !audioModule.initialized}
                onClick={() => void quickSwitch()}
              >
                {switching ? "Switching…" : "Switch output"}
              </button>
              <button className="btn" type="button" onClick={() => onOpenModule(audioModule.id)}>
                Open Audio Switcher
              </button>
            </div>
          )}
        </section>
      ) : null}

      <ModuleStrip
        title="Favorites"
        emptyTitle="No favorites yet"
        emptyDescription="Star a module to keep it one click away on this dashboard and in the navigation rail."
        modules={favoriteModules}
        favoriteIds={settings.favoriteModules}
        onOpenModule={onOpenModule}
        onToggleFavorite={onToggleFavorite}
      />

      <ModuleStrip
        title="Recently used"
        emptyTitle="Nothing opened yet"
        emptyDescription="Modules you open will appear here so you can jump back without scanning the full list."
        modules={recentModules}
        favoriteIds={settings.favoriteModules}
        onOpenModule={onOpenModule}
        onToggleFavorite={onToggleFavorite}
      />

      <section className="stack">
        <h2 className="section-title">All modules</h2>
        {modules.length === 0 ? (
          <EmptyState
            title="No modules registered"
            description="The host did not report any utility modules. Restart the app, then retry if this continues."
          />
        ) : (
          <div className="card-grid">
            {modules.map((module) => (
              <ModuleCard
                key={module.id}
                module={module}
                favorite={settings.favoriteModules.includes(module.id)}
                onOpen={() => onOpenModule(module.id)}
                onToggleFavorite={() => onToggleFavorite(module.id)}
              />
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

function ModuleStrip({
  title,
  emptyTitle,
  emptyDescription,
  modules,
  favoriteIds,
  onOpenModule,
  onToggleFavorite,
}: {
  title: string;
  emptyTitle: string;
  emptyDescription: string;
  modules: ModuleInfo[];
  favoriteIds: string[];
  onOpenModule: (id: string) => void;
  onToggleFavorite: (id: string) => void;
}) {
  return (
    <section className="stack">
      <h2 className="section-title">{title}</h2>
      {modules.length === 0 ? (
        <EmptyState title={emptyTitle} description={emptyDescription} />
      ) : (
        <div className="chip-row">
          {modules.map((module) => (
            <div className="module-chip" key={`${title}-${module.id}`}>
              <button className="chip-main" type="button" onClick={() => onOpenModule(module.id)}>
                <span aria-hidden="true">{moduleIcon(module.icon)}</span>
                {module.name}
              </button>
              <button
                className={`icon-btn ${favoriteIds.includes(module.id) ? "active" : ""}`}
                type="button"
                aria-pressed={favoriteIds.includes(module.id)}
                aria-label={
                  favoriteIds.includes(module.id)
                    ? `Remove ${module.name} from favorites`
                    : `Add ${module.name} to favorites`
                }
                onClick={() => onToggleFavorite(module.id)}
              >
                <Star size={14} fill={favoriteIds.includes(module.id) ? "currentColor" : "none"} />
              </button>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

function ModuleCard({
  module,
  favorite,
  onOpen,
  onToggleFavorite,
}: {
  module: ModuleInfo;
  favorite: boolean;
  onOpen: () => void;
  onToggleFavorite: () => void;
}) {
  return (
    <section className="card stack">
      <div className="row">
        <h3>{module.name}</h3>
        <span className={`pill ${module.initialized ? "ok" : "warn"}`}>
          {module.initialized ? "Ready" : "Unavailable"}
        </span>
      </div>
      <p className="muted">{module.description}</p>
      {module.error ? <p className="danger-text">{module.error}</p> : null}
      <div className="row">
        <button className="btn" type="button" onClick={onOpen} disabled={!module.initialized}>
          Open
        </button>
        <button
          className={`icon-btn ${favorite ? "active" : ""}`}
          type="button"
          aria-pressed={favorite}
          aria-label={favorite ? `Remove ${module.name} from favorites` : `Add ${module.name} to favorites`}
          onClick={onToggleFavorite}
        >
          <Star size={14} fill={favorite ? "currentColor" : "none"} />
        </button>
      </div>
    </section>
  );
}
