import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  DEFAULT_AUDIO_SWITCHER_SETTINGS,
  DEFAULT_SETTINGS,
  type AppSettings,
  type AudioDevice,
  type AudioSwitcherSettings,
  type AudioSwitcherState,
  type DeviceSlot,
  type Diagnostics,
  type HealthStatus,
  type ModuleCatalog,
  type ModuleInfo,
  DEFAULT_YOUTUBE_PLAYER_SETTINGS,
  DEFAULT_DISCORD_PROFILES_SETTINGS,
  type DiagnosticLogEntry,
  type DiscordProfilesState,
  type ThemePreference,
  type UpdateCheckResult,
  type UpdateProgress,
  type YoutubePlayerState,
  type YoutubeUrl,
} from "../types";

const FALLBACK_MODULES: ModuleInfo[] = [
  {
    id: "audio-switcher",
    name: "Audio Switcher",
    description:
      "Toggle the default playback device between two outputs with a global shortcut.",
    icon: "speaker",
    version: "0.1.2",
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
    version: "0.1.2",
    capabilities: ["settings", "processAudioRouting", "embeddedPlayback"],
    initialized: true,
    error: null,
  },
  {
    id: "discord-profiles",
    name: "Discord Voice Profiles (Experimental)",
    description:
      "Investigate whether Discord Input Profile can be switched in the background without interfering with a game.",
    icon: "mic",
    version: "0.1.2",
    capabilities: ["settings", "globalShortcut"],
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
        description: "Device selected when neither A nor B is the current output.",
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
      {
        key: "shortcutEnabled",
        label: "Enable global shortcut",
        description: "Turn the Device A / Device B shortcut on or off without restarting.",
        kind: "boolean",
        default: true,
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
  "discord-profiles": {
    fields: [
      {
        key: "voiceIsolationHotkey",
        label: "Voice Isolation shortcut",
        description: "Global hotkey that requests Discord's Voice Isolation Input Profile.",
        kind: "shortcut",
        default: "Ctrl+Alt+F9",
      },
      {
        key: "studioHotkey",
        label: "Studio shortcut",
        description: "Global hotkey that requests Discord's Studio Input Profile.",
        kind: "shortcut",
        default: "Ctrl+Alt+F10",
      },
      {
        key: "hotkeysEnabled",
        label: "Enable global hotkeys",
        description: "Turn Discord profile hotkeys on or off without restarting.",
        kind: "boolean",
        default: true,
      },
      {
        key: "selectedBackend",
        label: "Automation backend",
        description: "Isolated backend used for inspection. Stage 1 defaults to Windows UI Automation.",
        kind: "string",
        default: "windows-uia",
      },
    ],
  },
};

const PREVIEW_DEVICES: AudioDevice[] = [
  { id: "preview-speakers", name: "Preview Speakers", isDefault: true, isAvailable: true },
  { id: "preview-headset", name: "Preview Headset", isDefault: false, isAvailable: true },
  { id: "preview-hdmi", name: "Preview HDMI", isDefault: false, isAvailable: true },
];

let memorySettings: AppSettings = {
  ...DEFAULT_SETTINGS,
  updates: { ...DEFAULT_SETTINGS.updates },
  favoriteModules: [],
  recentModules: [],
};
const memoryModuleSettings: Record<string, Record<string, unknown>> = {};
let previewDevices: AudioDevice[] = PREVIEW_DEVICES.map((device) => ({ ...device }));
const previewListeners = new Set<(state: AudioSwitcherState) => void>();
const previewYoutubeListeners = new Set<(state: YoutubePlayerState) => void>();
const previewDiscordListeners = new Set<(state: DiscordProfilesState) => void>();
let previewDiscordLogs: DiagnosticLogEntry[] = [];
let previewYoutubeBoundId: string | null = "preview-speakers";
let previewYoutubeNotice: string | null = null;

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function errorMessage(err: unknown): string {
  if (err instanceof Error) {
    return err.message;
  }
  if (typeof err === "string") {
    return err;
  }
  if (err && typeof err === "object" && "message" in err && typeof err.message === "string") {
    return err.message;
  }
  return String(err);
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (err) {
    throw new Error(errorMessage(err));
  }
}

export async function getModuleCatalog(): Promise<ModuleCatalog> {
  if (!isTauriRuntime()) {
    return { modules: FALLBACK_MODULES, schemas: FALLBACK_SCHEMAS };
  }
  return call<ModuleCatalog>("get_module_catalog");
}

function normalizeSettings(settings: AppSettings): AppSettings {
  return {
    ...DEFAULT_SETTINGS,
    ...settings,
    updates: { ...DEFAULT_SETTINGS.updates, ...settings.updates },
    favoriteModules: settings.favoriteModules ?? [],
    recentModules: settings.recentModules ?? [],
  };
}

export async function getSettings(): Promise<AppSettings> {
  if (!isTauriRuntime()) {
    return normalizeSettings(memorySettings);
  }
  return normalizeSettings(await call<AppSettings>("get_settings"));
}

export async function updateSettings(settings: AppSettings): Promise<AppSettings> {
  if (!isTauriRuntime()) {
    memorySettings = {
      ...settings,
      favoriteModules: [...settings.favoriteModules],
      recentModules: [...settings.recentModules],
    };
    return memorySettings;
  }
  return call<AppSettings>("update_settings", { settings });
}

export async function toggleFavoriteModule(moduleId: string): Promise<AppSettings> {
  if (!isTauriRuntime()) {
    const favorites = memorySettings.favoriteModules.includes(moduleId)
      ? memorySettings.favoriteModules.filter((id) => id !== moduleId)
      : [...memorySettings.favoriteModules, moduleId];
    memorySettings = { ...memorySettings, favoriteModules: favorites };
    return memorySettings;
  }
  return call<AppSettings>("toggle_favorite_module", { moduleId });
}

export async function recordRecentModule(moduleId: string): Promise<AppSettings> {
  if (!isTauriRuntime()) {
    const recentModules = [
      moduleId,
      ...memorySettings.recentModules.filter((id) => id !== moduleId),
    ].slice(0, 8);
    memorySettings = { ...memorySettings, recentModules };
    return memorySettings;
  }
  return call<AppSettings>("record_recent_module", { moduleId });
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
    if (moduleId === "audio-switcher") {
      emitPreviewState();
    }
    if (moduleId === "youtube-player") {
      const remembered = (settings.rememberedOutputDevice as string | null) ?? null;
      if (remembered) {
        previewYoutubeBoundId = remembered;
      }
      emitPreviewYoutubeState();
    }
    if (moduleId === "discord-profiles") {
      emitPreviewDiscordState();
    }
    return settings;
  }
  return call<Record<string, unknown>>("set_module_settings", { moduleId, settings });
}

export async function getHealth(): Promise<HealthStatus> {
  if (!isTauriRuntime()) {
    return {
      ok: true,
      appVersion: "0.1.2",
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
      appVersion: "0.1.2",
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

export async function listAudioDevices(): Promise<AudioDevice[]> {
  if (!isTauriRuntime()) {
    return previewDevices.filter((device) => device.isAvailable);
  }
  return call<AudioDevice[]>("list_audio_devices");
}

export async function getAudioSwitcherState(): Promise<AudioSwitcherState> {
  if (!isTauriRuntime()) {
    return previewState();
  }
  return call<AudioSwitcherState>("get_audio_switcher_state");
}

export async function toggleAudioOutput(): Promise<AudioSwitcherState> {
  if (!isTauriRuntime()) {
    const settings = previewSettings();
    const current = previewDevices.find((device) => device.isDefault)?.id ?? null;
    let target = settings.deviceA;
    if (current && current === settings.deviceA) {
      target = settings.deviceB;
    } else if (current && current === settings.deviceB) {
      target = settings.deviceA;
    } else if (settings.deviceA) {
      const deviceA = previewDevices.find((device) => device.id === settings.deviceA);
      if (!deviceA?.isAvailable && settings.deviceB) {
        target = settings.deviceB;
      }
    } else {
      target = settings.deviceB;
    }
    if (!target) {
      throw new Error("Configure Device A and Device B in Settings.");
    }
    return previewSelect(target);
  }
  return call<AudioSwitcherState>("toggle_audio_output");
}

export async function selectAudioDevice(deviceId: string): Promise<AudioSwitcherState> {
  if (!isTauriRuntime()) {
    return previewSelect(deviceId);
  }
  return call<AudioSwitcherState>("select_audio_device", { deviceId });
}

export async function getYoutubePlayerState(): Promise<YoutubePlayerState> {
  if (!isTauriRuntime()) {
    return previewYoutubeState();
  }
  return call<YoutubePlayerState>("get_youtube_player_state");
}

export async function selectYoutubeOutputDevice(deviceId: string): Promise<YoutubePlayerState> {
  if (!isTauriRuntime()) {
    const target = previewDevices.find((device) => device.id === deviceId && device.isAvailable);
    if (!target) {
      throw new Error(`Playback device '${deviceId}' is not connected.`);
    }
    previewYoutubeBoundId = deviceId;
    previewYoutubeNotice = null;
    memoryModuleSettings["youtube-player"] = {
      ...(memoryModuleSettings["youtube-player"] ?? defaultsFor("youtube-player")),
      rememberedOutputDevice: deviceId,
    };
    const state = previewYoutubeState();
    emitPreviewYoutubeState(state);
    return state;
  }
  return call<YoutubePlayerState>("select_youtube_output_device", { deviceId });
}

export async function setYoutubeVolume(volume: number): Promise<YoutubePlayerState> {
  if (!isTauriRuntime()) {
    memoryModuleSettings["youtube-player"] = {
      ...(memoryModuleSettings["youtube-player"] ?? defaultsFor("youtube-player")),
      volume,
    };
    const state = previewYoutubeState();
    emitPreviewYoutubeState(state);
    return state;
  }
  return call<YoutubePlayerState>("set_youtube_volume", { volume });
}

export async function refreshYoutubeAudioRouting(): Promise<YoutubePlayerState> {
  if (!isTauriRuntime()) {
    return previewYoutubeState();
  }
  return call<YoutubePlayerState>("refresh_youtube_audio_routing");
}

export async function clearYoutubeFallbackNotice(): Promise<YoutubePlayerState> {
  if (!isTauriRuntime()) {
    previewYoutubeNotice = null;
    return previewYoutubeState();
  }
  return call<YoutubePlayerState>("clear_youtube_fallback_notice");
}

export async function subscribeYoutubePlayer(
  onChange: (state: YoutubePlayerState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewYoutubeListeners.add(onChange);
    return () => {
      previewYoutubeListeners.delete(onChange);
    };
  }
  return listen<YoutubePlayerState>("youtube-player://changed", (event) => {
    onChange(event.payload);
  });
}

export async function checkForUpdates(): Promise<UpdateCheckResult> {
  if (!isTauriRuntime()) {
    return {
      status: "unconfigured",
      reason:
        "Browser preview cannot reach the GitHub Releases updater. Run the desktop app to check for updates.",
    };
  }
  return call<UpdateCheckResult>("check_for_updates");
}

export async function installUpdate(): Promise<void> {
  if (!isTauriRuntime()) {
    throw new Error("Updates can only be installed from the desktop app.");
  }
  return call<void>("install_update");
}

export async function getUpdateStatus(): Promise<UpdateCheckResult | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return call<UpdateCheckResult | null>("get_update_status");
}

export async function subscribeUpdateStatus(
  onChange: (status: UpdateCheckResult) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  return listen<UpdateCheckResult>("updater://status", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeUpdateProgress(
  onChange: (progress: UpdateProgress) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  return listen<UpdateProgress>("updater://progress", (event) => {
    onChange(event.payload);
  });
}

function previewDiscordSettings() {
  const stored = memoryModuleSettings["discord-profiles"] ?? defaultsFor("discord-profiles");
  return {
    voiceIsolationHotkey:
      (stored.voiceIsolationHotkey as string | undefined) ??
      DEFAULT_DISCORD_PROFILES_SETTINGS.voiceIsolationHotkey,
    studioHotkey:
      (stored.studioHotkey as string | undefined) ?? DEFAULT_DISCORD_PROFILES_SETTINGS.studioHotkey,
    hotkeysEnabled:
      (stored.hotkeysEnabled as boolean | undefined) ??
      DEFAULT_DISCORD_PROFILES_SETTINGS.hotkeysEnabled,
    selectedBackend:
      (stored.selectedBackend as string | undefined) ??
      DEFAULT_DISCORD_PROFILES_SETTINGS.selectedBackend,
  };
}

function previewDiscordState(): DiscordProfilesState {
  const settings = previewDiscordSettings();
  return {
    detection: { detected: false, processes: [], windows: [], ipcPipes: [] },
    backend: {
      id: "preview",
      label: "Browser preview",
      available: false,
      switchingSupported: false,
      verificationSupported: false,
      supportLevel: "experimental",
      notes: "Run the desktop app to inspect a live Discord client.",
    },
    rpcProbe: null,
    verifiedProfile: null,
    profileVerificationAvailable: false,
    switchingSupported: false,
    settings,
    hotkeys: {
      enabled: settings.hotkeysEnabled,
      voiceIsolation: {
        shortcut: settings.voiceIsolationHotkey,
        registered: false,
        error: settings.hotkeysEnabled ? "Browser preview cannot register global hotkeys." : null,
      },
      studio: {
        shortcut: settings.studioHotkey,
        registered: false,
        error: settings.hotkeysEnabled ? "Browser preview cannot register global hotkeys." : null,
      },
    },
    lastError: null,
    lastMessage: "Browser preview cannot inspect Discord.",
    lastInspection: null,
    capabilities: [
      {
        name: "Discord process and window detection",
        level: "supported",
        detail: "Available in the desktop app.",
      },
      {
        name: "Voice Isolation / Studio switching",
        level: "unsupported",
        detail: "Stage 1 keeps switching disabled until a signed-in client confirms a safe method.",
      },
    ],
  };
}

function emitPreviewDiscordState(state: DiscordProfilesState = previewDiscordState()) {
  for (const listener of previewDiscordListeners) {
    listener(state);
  }
}

export async function getDiscordProfilesState(): Promise<DiscordProfilesState> {
  if (!isTauriRuntime()) {
    return previewDiscordState();
  }
  return call<DiscordProfilesState>("get_discord_profiles_state");
}

export async function testDiscordDetection(): Promise<DiscordProfilesState> {
  if (!isTauriRuntime()) {
    const state = previewDiscordState();
    emitPreviewDiscordState(state);
    return state;
  }
  return call<DiscordProfilesState>("test_discord_detection");
}

export async function inspectDiscordAccessibility(): Promise<DiscordProfilesState> {
  if (!isTauriRuntime()) {
    throw new Error("Accessibility inspection requires the desktop app.");
  }
  return call<DiscordProfilesState>("inspect_discord_accessibility");
}

export async function testDiscordBackgroundInteraction(): Promise<DiscordProfilesState> {
  if (!isTauriRuntime()) {
    throw new Error("Background accessibility tests require the desktop app.");
  }
  return call<DiscordProfilesState>("test_discord_background_interaction");
}

export async function switchDiscordProfile(
  profile: "voiceIsolation" | "studio",
): Promise<DiscordProfilesState> {
  if (!isTauriRuntime()) {
    throw new Error("Input Profile switching is disabled in Stage 1 and requires the desktop app.");
  }
  return call<DiscordProfilesState>("switch_discord_profile", { profile });
}

export async function probeDiscordRpc(): Promise<DiscordProfilesState> {
  if (!isTauriRuntime()) {
    throw new Error("Discord RPC probing requires the desktop app.");
  }
  return call<DiscordProfilesState>("probe_discord_rpc");
}

export async function getDiscordProfileLogs(): Promise<DiagnosticLogEntry[]> {
  if (!isTauriRuntime()) {
    return previewDiscordLogs;
  }
  return call<DiagnosticLogEntry[]>("get_discord_profile_logs");
}

export async function subscribeDiscordProfiles(
  onChange: (state: DiscordProfilesState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewDiscordListeners.add(onChange);
    return () => {
      previewDiscordListeners.delete(onChange);
    };
  }
  return listen<DiscordProfilesState>("discord-profiles://changed", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeAudioSwitcher(
  onChange: (state: AudioSwitcherState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewListeners.add(onChange);
    return () => {
      previewListeners.delete(onChange);
    };
  }
  return listen<AudioSwitcherState>("audio-switcher://changed", (event) => {
    onChange(event.payload);
  });
}

function defaultsFor(moduleId: string): Record<string, unknown> {
  const schema = FALLBACK_SCHEMAS[moduleId];
  if (!schema) {
    return {};
  }
  return Object.fromEntries(schema.fields.map((field) => [field.key, field.default]));
}

function previewSettings(): AudioSwitcherSettings {
  const stored = memoryModuleSettings["audio-switcher"] ?? defaultsFor("audio-switcher");
  return {
    deviceA: (stored.deviceA as string | null) ?? DEFAULT_AUDIO_SWITCHER_SETTINGS.deviceA,
    deviceB: (stored.deviceB as string | null) ?? DEFAULT_AUDIO_SWITCHER_SETTINGS.deviceB,
    fallbackDevice:
      (stored.fallbackDevice as string | null) ?? DEFAULT_AUDIO_SWITCHER_SETTINGS.fallbackDevice,
    globalShortcut:
      (stored.globalShortcut as string | undefined) ?? DEFAULT_AUDIO_SWITCHER_SETTINGS.globalShortcut,
    shortcutEnabled:
      (stored.shortcutEnabled as boolean | undefined) ??
      DEFAULT_AUDIO_SWITCHER_SETTINGS.shortcutEnabled,
  };
}

function previewSlot(id: string | null): DeviceSlot {
  if (!id) {
    return { configuredId: null, name: null, available: false, isDefault: false };
  }
  const device = previewDevices.find((entry) => entry.id === id);
  return {
    configuredId: id,
    name: device?.name ?? id,
    available: Boolean(device?.isAvailable),
    isDefault: Boolean(device?.isDefault),
  };
}

function previewState(): AudioSwitcherState {
  const settings = previewSettings();
  return {
    devices: previewDevices.filter((device) => device.isAvailable),
    currentDevice: previewDevices.find((device) => device.isDefault) ?? null,
    deviceA: previewSlot(settings.deviceA),
    deviceB: previewSlot(settings.deviceB),
    fallback: previewSlot(settings.fallbackDevice),
    settings,
    lastError: null,
    shortcutRegistered: settings.shortcutEnabled,
    shortcutError: null,
  };
}

function previewSelect(deviceId: string): AudioSwitcherState {
  const target = previewDevices.find((device) => device.id === deviceId && device.isAvailable);
  if (!target) {
    throw new Error(`Playback device '${deviceId}' is not connected.`);
  }
  previewDevices = previewDevices.map((device) => ({
    ...device,
    isDefault: device.id === deviceId,
  }));
  const state = previewState();
  emitPreviewState(state);
  return state;
}

function emitPreviewState(state: AudioSwitcherState = previewState()) {
  for (const listener of previewListeners) {
    listener(state);
  }
}

function previewYoutubeSettings() {
  const stored = memoryModuleSettings["youtube-player"] ?? defaultsFor("youtube-player");
  return {
    rememberedOutputDevice:
      (stored.rememberedOutputDevice as string | null) ??
      DEFAULT_YOUTUBE_PLAYER_SETTINGS.rememberedOutputDevice,
    volume: (stored.volume as number | undefined) ?? DEFAULT_YOUTUBE_PLAYER_SETTINGS.volume,
  };
}

function previewYoutubeState(): YoutubePlayerState {
  const settings = previewYoutubeSettings();
  const devices = previewDevices.filter((device) => device.isAvailable);
  const defaultDevice = devices.find((device) => device.isDefault) ?? null;
  const boundDevice = devices.find((device) => device.id === previewYoutubeBoundId) ?? defaultDevice;
  const rememberedAvailable = settings.rememberedOutputDevice
    ? devices.some((device) => device.id === settings.rememberedOutputDevice)
    : false;
  return {
    devices,
    defaultDevice,
    boundDevice,
    rememberedDeviceId: settings.rememberedOutputDevice,
    rememberedDeviceAvailable: rememberedAvailable,
    volume: settings.volume,
    routedPids: [],
    fallbackNotice: previewYoutubeNotice,
    lastError: null,
    settings,
  };
}

function emitPreviewYoutubeState(state: YoutubePlayerState = previewYoutubeState()) {
  for (const listener of previewYoutubeListeners) {
    listener(state);
  }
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
