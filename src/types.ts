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
  favoriteModules: string[];
  recentModules: string[];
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

export interface YoutubePlayerSettings {
  rememberedOutputDevice: string | null;
  volume: number;
}

export interface YoutubePlayerState {
  devices: AudioDevice[];
  defaultDevice: AudioDevice | null;
  boundDevice: AudioDevice | null;
  rememberedDeviceId: string | null;
  rememberedDeviceAvailable: boolean;
  volume: number;
  routedPids: number[];
  fallbackNotice: string | null;
  lastError: string | null;
  settings: YoutubePlayerSettings;
}

export interface AudioDevice {
  id: string;
  name: string;
  isDefault: boolean;
  isAvailable: boolean;
}

export interface AudioSwitcherSettings {
  deviceA: string | null;
  deviceB: string | null;
  fallbackDevice: string | null;
  globalShortcut: string;
  shortcutEnabled: boolean;
}

export interface DeviceSlot {
  configuredId: string | null;
  name: string | null;
  available: boolean;
  isDefault: boolean;
}

export interface AudioSwitcherState {
  devices: AudioDevice[];
  currentDevice: AudioDevice | null;
  deviceA: DeviceSlot;
  deviceB: DeviceSlot;
  fallback: DeviceSlot;
  settings: AudioSwitcherSettings;
  lastError: string | null;
  shortcutRegistered: boolean;
  shortcutError: string | null;
}

export type UpdateCheckResult =
  | { status: "upToDate"; currentVersion: string; message: string }
  | {
      status: "updateAvailable";
      version: string;
      notes: string | null;
      date: string | null;
      currentVersion: string;
    }
  | { status: "unconfigured"; reason: string }
  | { status: "error"; message: string; offline: boolean };

export interface UpdateProgress {
  phase: "started" | "downloading" | "verifying" | "installing" | "finished" | "error" | string;
  downloaded: number;
  total: number | null;
  percent: number | null;
  message: string | null;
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
  favoriteModules: [],
  recentModules: [],
};

export const MAX_RECENT_MODULES = 8;

export const DEFAULT_AUDIO_SWITCHER_SETTINGS: AudioSwitcherSettings = {
  deviceA: null,
  deviceB: null,
  fallbackDevice: null,
  globalShortcut: "Ctrl+Alt+A",
  shortcutEnabled: true,
};

export const DEFAULT_YOUTUBE_PLAYER_SETTINGS: YoutubePlayerSettings = {
  rememberedOutputDevice: null,
  volume: 80,
};
