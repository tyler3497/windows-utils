import { useCallback, useEffect, useState } from "react";
import { updateStatusLabel, updateStatusMessage } from "../components/UpdateBanner";
import {
  getAudioSwitcherState,
  subscribeAudioSwitcher,
  toggleAudioOutput,
} from "../lib/ipc";
import type { AudioSwitcherState, HealthStatus, ModuleInfo, UpdateCheckResult } from "../types";

interface DashboardProps {
  modules: ModuleInfo[];
  health: HealthStatus | null;
  updateStatus: UpdateCheckResult | null;
  checkingUpdates: boolean;
  onCheckUpdates: () => void;
  onOpenModule: (id: string) => void;
}

export function Dashboard({
  modules,
  health,
  updateStatus,
  checkingUpdates,
  onCheckUpdates,
  onOpenModule,
}: DashboardProps) {
  const [audio, setAudio] = useState<AudioSwitcherState | null>(null);
  const [audioError, setAudioError] = useState<string | null>(null);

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
    let unlisten: (() => void) | undefined;
    void subscribeAudioSwitcher(() => {
      void refreshAudio();
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, [refreshAudio]);

  async function quickSwitch() {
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
    }
  }

  const pillClass =
    updateStatus?.status === "upToDate"
      ? "ok"
      : updateStatus?.status === "updateAvailable"
        ? "ok"
        : updateStatus?.status === "error"
          ? "warn"
          : "";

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

        <section className="card stack">
          <div className="row">
            <h2>Updates</h2>
            <span className={`pill ${pillClass}`}>{updateStatusLabel(updateStatus)}</span>
          </div>
          <p className="muted">{updateStatusMessage(updateStatus)}</p>
          <div>
            <button className="btn" type="button" onClick={onCheckUpdates} disabled={checkingUpdates}>
              {checkingUpdates ? "Checking…" : "Check for updates"}
            </button>
          </div>
        </section>
      </div>

      <div>
        <h2 style={{ fontSize: 16, marginBottom: 12 }}>Modules</h2>
        <div className="card-grid">
          {modules.map((module) =>
            module.id === "audio-switcher" ? (
              <section className="card stack" key={module.id}>
                <div className="row">
                  <h3>{module.name}</h3>
                  <span className={`pill ${module.initialized ? "ok" : "warn"}`}>
                    {module.initialized ? "Ready" : "Unavailable"}
                  </span>
                </div>
                <p className="muted">
                  Active output: {audio?.currentDevice?.name ?? "Checking devices…"}
                </p>
                {audioError ? <p style={{ color: "var(--danger)" }}>{audioError}</p> : null}
                <div className="row">
                  <button className="btn primary" type="button" onClick={() => void quickSwitch()}>
                    Switch
                  </button>
                  <button className="btn" type="button" onClick={() => onOpenModule(module.id)}>
                    Open
                  </button>
                </div>
              </section>
            ) : (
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
            ),
          )}
        </div>
      </div>
    </div>
  );
}
