import {
  AudioLines,
  CirclePlay,
  House,
  Info,
  LayoutGrid,
  Settings,
  Speaker,
} from "lucide-react";
import type { AppRoute, ModuleInfo } from "../types";

interface NavRailProps {
  route: AppRoute;
  modules: ModuleInfo[];
  favoriteIds: string[];
  onNavigate: (route: AppRoute) => void;
}

const CORE_ITEMS: { route: AppRoute; label: string; icon: typeof House }[] = [
  { route: "dashboard", label: "Dashboard", icon: House },
  { route: "settings", label: "Settings", icon: Settings },
  { route: "about", label: "About", icon: Info },
];

export function moduleIcon(icon: string) {
  if (icon === "speaker") return <Speaker size={16} />;
  if (icon === "play") return <CirclePlay size={16} />;
  if (icon === "waveform") return <AudioLines size={16} />;
  return <LayoutGrid size={16} />;
}

export function NavRail({ route, modules, favoriteIds, onNavigate }: NavRailProps) {
  const favorites = favoriteIds
    .map((id) => modules.find((module) => module.id === id))
    .filter((module): module is ModuleInfo => Boolean(module));

  return (
    <aside className="nav-rail">
      <div className="nav-brand">
        <div className="nav-mark" aria-hidden="true">
          WU
        </div>
        <div>
          <strong>Windows Utils</strong>
          <div className="muted" style={{ fontSize: 12 }}>
            Utility hub
          </div>
        </div>
      </div>

      <nav className="stack" style={{ gap: 4 }} aria-label="Hub">
        <div className="nav-section-label">Hub</div>
        {CORE_ITEMS.map((item) => {
          const Icon = item.icon;
          return (
            <button
              key={item.route}
              type="button"
              className={`nav-item ${route === item.route ? "active" : ""}`}
              aria-current={route === item.route ? "page" : undefined}
              onClick={() => onNavigate(item.route)}
            >
              <span className="nav-icon" aria-hidden="true">
                <Icon size={16} />
              </span>
              {item.label}
            </button>
          );
        })}
      </nav>

      {favorites.length > 0 ? (
        <nav className="stack" style={{ gap: 4 }} aria-label="Favorite modules">
          <div className="nav-section-label">Favorites</div>
          {favorites.map((module) => (
            <ModuleNavButton
              key={`fav-${module.id}`}
              module={module}
              route={route}
              onNavigate={onNavigate}
            />
          ))}
        </nav>
      ) : null}

      <nav className="stack" style={{ gap: 4 }} aria-label="Modules">
        <div className="nav-section-label">Modules</div>
        {modules.length === 0 ? (
          <div className="muted" style={{ padding: "6px 10px" }}>
            No modules registered
          </div>
        ) : (
          modules.map((module) => (
            <ModuleNavButton
              key={module.id}
              module={module}
              route={route}
              onNavigate={onNavigate}
            />
          ))
        )}
      </nav>
    </aside>
  );
}

function ModuleNavButton({
  module,
  route,
  onNavigate,
}: {
  module: ModuleInfo;
  route: AppRoute;
  onNavigate: (route: AppRoute) => void;
}) {
  const moduleRoute = `module:${module.id}` as AppRoute;
  return (
    <button
      type="button"
      className={`nav-item ${route === moduleRoute ? "active" : ""}`}
      aria-current={route === moduleRoute ? "page" : undefined}
      onClick={() => onNavigate(moduleRoute)}
    >
      <span className="nav-icon" aria-hidden="true">
        {moduleIcon(module.icon)}
      </span>
      <span className="nav-item-label">{module.name}</span>
      {!module.initialized ? (
        <span className="pill warn" title={module.error ?? "Unavailable"}>
          Off
        </span>
      ) : null}
    </button>
  );
}
