import { invoke } from "@tauri-apps/api/core";
import {
  DEFAULT_SETTINGS,
  type AppSettings,
  type Diagnostics,
  type HealthStatus,
  type ModuleCatalog,
  type ModuleInfo,
  type ThemePreference,
  type YoutubeUrl,
} from "../types";

const FALLBACK_MODULES: ModuleInfo[] = [
  {
    id: "audio-switcher",
    name: "Audio Switcher",
    description:
      "Toggle the default playback device between two outputs with a global shortcut.",
    icon: "speaker",
    version: "0.1.0",
    capabilities: ["settings", "audioDevices", "globalShortcut"],
    initialized: true,
    error: null,
  },
  {
    id: "youtube-player",
    name: "YouTube Player",
    description:
      "Play YouTube audio through a dedicated output device without changing the system default.",
    icon: "play",
    version: "0.1.0",
    capabilities: ["settings", "processAudioRouting", "embeddedPlayback"],
    initialized: true,
    error: null,
  },
];

const FALLBACK_SCHEMAS: ModuleCatalog["schemas"] = {
  "audio-switcher": {
    fields: [
      {
        key: "deviceA",
        label: "Device A",
        description: "Primary playback device used by the toggle.",
        kind: "device",
        default: null,
      },
      {
        key: "deviceB",
        label: "Device B",
        description: "Secondary playback device used by the toggle.",
        kind: "device",
        default: null,
      },
      {
        key: "fallbackDevice",
        label: "Fallback device",
        description: "Device selected when A or B is unavailable.",
        kind: "device",
        default: null,
      },
      {
        key: "globalShortcut",
        label: "Global shortcut",
        description: "System-wide shortcut that toggles Device A and Device B.",
        kind: "shortcut",
        default: "Ctrl+Alt+A",
      },
    ],
  },
  "youtube-player": {
    fields: [
      {
        key: "rememberedOutputDevice",
        label: "Remembered output device",
        description: "Playback device restored the next time the player starts.",
        kind: "device",
        default: null,
      },
      {
        key: "volume",
        label: "Volume",
        description: "Player volume from 0 to 100.",
        kind: "integer",
        default: 80,
      },
    ],
  },
};

let memorySettings: AppSettings = { ...DEFAULT_SETTINGS, updates: { ...DEFAULT_SETTINGS.updates } };
const memoryModuleSettings: Record<string, Record<string, unknown>> = {};

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(command, args);
}

export async function getModuleCatalog(): Promise<ModuleCatalog> {
  if (!isTauriRuntime()) {
    return { modules: FALLBACK_MODULES, schemas: FALLBACK_SCHEMAS };
  }
  return call<ModuleCatalog>("get_module_catalog");
}

export async function getSettings(): Promise<AppSettings> {
  if (!isTauriRuntime()) {
    return memorySettings;
  }
  return call<AppSettings>("get_settings");
}

export async function updateSettings(settings: AppSettings): Promise<AppSettings> {
  if (!isTauriRuntime()) {
    memorySettings = settings;
    return memorySettings;
  }
  return call<AppSettings>("update_settings", { settings });
}

export async function setTheme(theme: ThemePreference): Promise<ThemePreference> {
  if (!isTauriRuntime()) {
    memorySettings = { ...memorySettings, theme };
    return theme;
  }
  return call<ThemePreference>("set_theme", { theme });
}

export async function getModuleSettings(moduleId: string): Promise<Record<string, unknown>> {
  if (!isTauriRuntime()) {
    return memoryModuleSettings[moduleId] ?? defaultsFor(moduleId);
  }
  return call<Record<string, unknown>>("get_module_settings", { moduleId });
}

export async function setModuleSettings(
  moduleId: string,
  settings: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  if (!isTauriRuntime()) {
    memoryModuleSettings[moduleId] = settings;
    return settings;
  }
  return call<Record<string, unknown>>("set_module_settings", { moduleId, settings });
}

export async function getHealth(): Promise<HealthStatus> {
  if (!isTauriRuntime()) {
    return {
      ok: true,
      appVersion: "0.1.0",
      databaseOk: true,
      moduleCount: FALLBACK_MODULES.length,
      failedModules: 0,
    };
  }
  return call<HealthStatus>("health");
}

export async function getDiagnostics(): Promise<Diagnostics> {
  if (!isTauriRuntime()) {
    return {
      appName: "Windows Utils",
      appVersion: "0.1.0",
      databasePath: "(browser preview)",
      databaseOk: true,
      schemaVersion: 2,
      modules: FALLBACK_MODULES,
      audioBackend: "preview",
      youtubeRouterBackend: "preview",
      startedAt: new Date().toISOString(),
    };
  }
  return call<Diagnostics>("diagnostics");
}

export async function validateYoutubeUrl(url: string): Promise<YoutubeUrl> {
  if (!isTauriRuntime()) {
    return previewParseYoutubeUrl(url);
  }
  return call<YoutubeUrl>("validate_youtube_url", { url });
}

function defaultsFor(moduleId: string): Record<string, unknown> {
  const schema = FALLBACK_SCHEMAS[moduleId];
  if (!schema) {
    return {};
  }
  return Object.fromEntries(schema.fields.map((field) => [field.key, field.default]));
}

function previewParseYoutubeUrl(input: string): YoutubeUrl {
  const trimmed = input.trim();
  const match =
    trimmed.match(
      /(?:youtube\.com\/(?:watch\?v=|embed\/|shorts\/|live\/)|youtu\.be\/)([A-Za-z0-9_-]{11})/,
    ) ?? trimmed.match(/[?&]v=([A-Za-z0-9_-]{11})/);
  if (!match) {
    throw new Error("Enter a valid YouTube URL.");
  }
  return {
    original: trimmed,
    videoId: match[1],
    canonicalUrl: `https://www.youtube.com/watch?v=${match[1]}`,
  };
}
