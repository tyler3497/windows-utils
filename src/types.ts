export type ThemePreference = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";
export type UpdateChannel = "stable" | "preview";

export type CoreView = "dashboard" | "settings" | "about";
export type AppRoute = CoreView | `module:${string}`;

export interface UpdatePreferences {
  checkOnStartup: boolean;
  autoDownload: boolean;
  channel: UpdateChannel;
}

export interface AppSettings {
  theme: ThemePreference;
  launchAtStartup: boolean;
  minimizeToTray: boolean;
  startMinimized: boolean;
  updates: UpdatePreferences;
}

export interface ModuleInfo {
  id: string;
  name: string;
  description: string;
  icon: string;
  version: string;
  capabilities: string[];
  initialized: boolean;
  error: string | null;
}

export type SettingKind = "string" | "boolean" | "integer" | "device" | "shortcut";

export interface SettingField {
  key: string;
  label: string;
  description: string;
  kind: SettingKind;
  default: unknown;
}

export interface ModuleSettingsSchema {
  fields: SettingField[];
}

export interface ModuleCatalog {
  modules: ModuleInfo[];
  schemas: Record<string, ModuleSettingsSchema>;
}

export interface HealthStatus {
  ok: boolean;
  appVersion: string;
  databaseOk: boolean;
  moduleCount: number;
  failedModules: number;
}

export interface Diagnostics {
  appName: string;
  appVersion: string;
  databasePath: string;
  databaseOk: boolean;
  schemaVersion: number;
  modules: ModuleInfo[];
  audioBackend: string;
  youtubeRouterBackend: string;
  startedAt: string;
}

export interface YoutubeUrl {
  original: string;
  videoId: string;
  canonicalUrl: string;
}

export const DEFAULT_SETTINGS: AppSettings = {
  theme: "system",
  launchAtStartup: false,
  minimizeToTray: true,
  startMinimized: false,
  updates: {
    checkOnStartup: true,
    autoDownload: false,
    channel: "stable",
  },
};
