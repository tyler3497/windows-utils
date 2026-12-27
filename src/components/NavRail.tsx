import type { AppRoute, ModuleInfo } from "../types";

interface NavRailProps {
  route: AppRoute;
  modules: ModuleInfo[];
  onNavigate: (route: AppRoute) => void;
}

const CORE_ITEMS: { route: AppRoute; label: string; icon: string }[] = [
  { route: "dashboard", label: "Dashboard", icon: "⌂" },
  { route: "settings", label: "Settings", icon: "⚙" },
  { route: "about", label: "About", icon: "ℹ" },
];

function moduleIcon(icon: string): string {
  if (icon === "speaker") return "♪";
  if (icon === "play") return "▶";
  return "▣";
}

export function NavRail({ route, modules, onNavigate }: NavRailProps) {
  return (
    <aside className="nav-rail">
      <div className="nav-brand">
        <div className="nav-mark">WU</div>
        <div>
          <strong>Windows Utils</strong>
          <div className="muted" style={{ fontSize: 12 }}>
            Utility hub
          </div>
        </div>
      </div>

      <div className="stack" style={{ gap: 4 }}>
        <div className="nav-section-label">Hub</div>
        {CORE_ITEMS.map((item) => (
          <button
            key={item.route}
            type="button"
            className={`nav-item ${route === item.route ? "active" : ""}`}
            onClick={() => onNavigate(item.route)}
          >
            <span className="nav-icon">{item.icon}</span>
            {item.label}
          </button>
        ))}
      </div>

      <div className="stack" style={{ gap: 4 }}>
        <div className="nav-section-label">Modules</div>
        {modules.length === 0 ? (
          <div className="muted" style={{ padding: "6px 10px" }}>
            No modules registered
          </div>
        ) : (
          modules.map((module) => {
            const moduleRoute = `module:${module.id}` as AppRoute;
            return (
              <button
                key={module.id}
                type="button"
                className={`nav-item ${route === moduleRoute ? "active" : ""}`}
                onClick={() => onNavigate(moduleRoute)}
              >
                <span className="nav-icon">{moduleIcon(module.icon)}</span>
                {module.name}
              </button>
            );
          })
        )}
      </div>
    </aside>
  );
}
