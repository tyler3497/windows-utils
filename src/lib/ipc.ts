import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  DEFAULT_AUDIO_SWITCHER_SETTINGS,
  DEFAULT_AUDIO_STUDIO_SETTINGS,
  DEFAULT_SETTINGS,
  type AppSettings,
  type AudioDevice,
  type AudioStudioSettings,
  type AudioStudioState,
  type ClipEditorState,
  type EditRecipe,
  type PlaybackSnapshot,
  type SoundboardButtonDraft,
  type SoundboardPlaybackSnapshot,
  type SoundboardSettings,
  type SoundboardState,
  type WaveformView,
  DEFAULT_SOUNDBOARD_SETTINGS,
  DEFAULT_AUDIO_MIXER_CONTROLS,
  EMPTY_AUDIO_MIXER_METERS,
  type AudioMixerControls,
  type AudioMixerMeters,
  type AudioMixerState,
  type AudioVirtualMicState,
  type AudioSettingsOverview,
  type VirtualMicSettings,
  DEFAULT_VIRTUAL_MIC_SETTINGS,
  EMPTY_VIRTUAL_MIC_METER,
  type AudioMixerChannelMeter,
  type AudioSwitcherSettings,
  type AudioSwitcherState,
  type DeviceSlot,
  type Diagnostics,
  type HealthStatus,
  type ModuleCatalog,
  type ModuleInfo,
  DEFAULT_YOUTUBE_PLAYER_SETTINGS,
  type SavedReplay,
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
    version: "0.2.0",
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
    version: "0.2.0",
    capabilities: ["settings", "processAudioRouting", "embeddedPlayback"],
    initialized: true,
    error: null,
  },
  {
    id: "audio-studio",
    name: "Audio Studio",
    description:
      "Capture system, application, or microphone audio and save an instant replay clip.",
    icon: "waveform",
    version: "0.2.0",
    capabilities: ["settings", "audioDevices", "globalShortcut"],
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
  "audio-studio": {
    fields: [
      {
        key: "bufferDurationSeconds",
        label: "Replay buffer duration",
        description: "Seconds of audio kept in the rolling Instant Replay buffer (5–300).",
        kind: "integer",
        default: 10,
      },
      {
        key: "captureMode",
        label: "Capture mode",
        description: "systemOutput, application, or microphone.",
        kind: "string",
        default: "systemOutput",
      },
      {
        key: "saveReplayHotkey",
        label: "Save Replay hotkey",
        description: "Global shortcut that writes the current replay buffer to a WAV file.",
        kind: "shortcut",
        default: "Ctrl+Alt+R",
      },
      {
        key: "saveReplayHotkeyEnabled",
        label: "Enable Save Replay hotkey",
        description: "Turn the Instant Replay save shortcut on or off.",
        kind: "boolean",
        default: true,
      },
      {
        key: "autoOpenEditorOnSave",
        label: "Auto-open in editor on save",
        description: "Open the Clip Editor with the new recording after Save Replay.",
        kind: "boolean",
        default: false,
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
const previewStudioListeners = new Set<(state: AudioStudioState) => void>();
const previewStudioSavedListeners = new Set<(state: AudioStudioState) => void>();
let previewStudioStatus: AudioStudioState["captureStatus"] = "idle";
let previewStudioFill = 0;
let previewStudioSeconds = 0;
let previewStudioRecordings: SavedReplay[] = [];
let previewStudioNotice: string | null = null;
let previewStudioSaved: SavedReplay | null = null;
let previewStudioTimer: number | null = null;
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
    if (moduleId === "audio-studio") {
      emitPreviewStudioState();
    }
    return settings;
  }
  return call<Record<string, unknown>>("set_module_settings", { moduleId, settings });
}

export async function getHealth(): Promise<HealthStatus> {
  if (!isTauriRuntime()) {
    return {
      ok: true,
      appVersion: "0.2.0",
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
      appVersion: "0.2.0",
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

export async function getAudioStudioState(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    return previewStudioState();
  }
  return call<AudioStudioState>("get_audio_studio_state");
}

export async function startAudioStudioCapture(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    previewStudioStatus = "capturing";
    previewStudioNotice = "Capture started.";
    startPreviewStudioTimer();
    return emitAndReturnStudio();
  }
  return call<AudioStudioState>("start_audio_studio_capture");
}

export async function stopAudioStudioCapture(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    previewStudioStatus = "idle";
    previewStudioNotice = "Capture stopped.";
    stopPreviewStudioTimer();
    return emitAndReturnStudio();
  }
  return call<AudioStudioState>("stop_audio_studio_capture");
}

export async function pauseAudioStudioCapture(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    previewStudioStatus = "paused";
    previewStudioNotice = "Capture paused.";
    return emitAndReturnStudio();
  }
  return call<AudioStudioState>("pause_audio_studio_capture");
}

export async function resumeAudioStudioCapture(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    previewStudioStatus = "capturing";
    previewStudioNotice = "Capture resumed.";
    startPreviewStudioTimer();
    return emitAndReturnStudio();
  }
  return call<AudioStudioState>("resume_audio_studio_capture");
}

export async function clearAudioStudioBuffer(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    previewStudioFill = 0;
    previewStudioSeconds = 0;
    previewStudioNotice = "Replay buffer cleared.";
    return emitAndReturnStudio();
  }
  return call<AudioStudioState>("clear_audio_studio_buffer");
}

export async function setAudioStudioBufferDuration(seconds: number): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    memoryModuleSettings["audio-studio"] = {
      ...(memoryModuleSettings["audio-studio"] ?? defaultsFor("audio-studio")),
      bufferDurationSeconds: seconds,
    };
    previewStudioNotice = `Buffer duration set to ${seconds} seconds.`;
    return emitAndReturnStudio();
  }
  return call<AudioStudioState>("set_audio_studio_buffer_duration", { seconds });
}

export async function setAudioStudioCaptureSource(
  settings: AudioStudioSettings,
): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    memoryModuleSettings["audio-studio"] = {
      ...(memoryModuleSettings["audio-studio"] ?? defaultsFor("audio-studio")),
      ...settings,
    };
    previewStudioNotice = "Capture source updated.";
    return emitAndReturnStudio();
  }
  return call<AudioStudioState>("set_audio_studio_capture_source", { settings });
}

export async function saveAudioStudioReplay(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    if (previewStudioSeconds <= 0) {
      throw new Error(
        "The replay buffer is empty. Start capture and wait for audio before saving.",
      );
    }
    const timestamp = new Date().toISOString();
    const filename = `replay-preview-${Date.now()}.wav`;
    previewStudioSaved = {
      id: `preview-${Date.now()}`,
      filename,
      path: `(browser preview)/${filename}`,
      timestamp,
      durationSeconds: previewStudioSeconds,
      source: previewStudioSettings().captureMode,
      missing: false,
    };
    previewStudioRecordings = [previewStudioSaved, ...previewStudioRecordings];
    previewStudioNotice = `Saved replay ${filename}.`;
    previewEditorClips = [
      {
        id: previewStudioSaved.id ?? filename,
        name: filename.replace(/\.wav$/, ""),
        description: "",
        category: "",
        sourceKind: "replay",
        sourceInfo: previewStudioSaved.source,
        originalPath: previewStudioSaved.path,
        renderedPath: null,
        durationSeconds: previewStudioSaved.durationSeconds,
        sampleRate: 48_000,
        channels: 2,
        createdAt: timestamp,
        updatedAt: timestamp,
        editRecipe: {
          trimStartSeconds: 0,
          trimEndSeconds: null,
          cuts: [],
          gain: 1,
          fadeInSeconds: 0,
          fadeOutSeconds: 0,
          speed: 1,
          preservePitch: true,
          pitchSemitones: 0,
          pitchCents: 0,
        },
        missing: false,
        renderedDurationSeconds: previewStudioSaved.durationSeconds,
      },
      ...previewEditorClips,
    ];
    previewSelectedClip = previewEditorClips[0] ?? null;
    const state = previewStudioState();
    emitPreviewStudioState(state);
    for (const listener of previewStudioSavedListeners) {
      listener(state);
    }
    if (state.settings.autoOpenEditorOnSave && state.lastSavedClipId) {
      for (const listener of previewOpenEditorListeners) {
        listener(state.lastSavedClipId);
      }
    }
    return state;
  }
  return call<AudioStudioState>("save_audio_studio_replay");
}

export async function refreshAudioStudioSources(): Promise<AudioStudioState> {
  if (!isTauriRuntime()) {
    return previewStudioState();
  }
  return call<AudioStudioState>("refresh_audio_studio_sources");
}

export async function subscribeAudioStudio(
  onChange: (state: AudioStudioState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewStudioListeners.add(onChange);
    return () => {
      previewStudioListeners.delete(onChange);
    };
  }
  return listen<AudioStudioState>("audio-studio://changed", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeAudioStudioSaved(
  onChange: (state: AudioStudioState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewStudioSavedListeners.add(onChange);
    return () => {
      previewStudioSavedListeners.delete(onChange);
    };
  }
  return listen<AudioStudioState>("audio-studio://saved", (event) => {
    onChange(event.payload);
  });
}

const previewOpenEditorListeners = new Set<(clipId: string) => void>();
const previewPlayheadListeners = new Set<(state: PlaybackSnapshot) => void>();
let previewEditorClips: ClipEditorState["clips"] = [];
let previewSelectedClip: ClipEditorState["selected"] = null;
let previewPlayback: PlaybackSnapshot = {
  status: "stopped",
  positionSeconds: 0,
  durationSeconds: 0,
  selectionStart: null,
  selectionEnd: null,
  previewSelection: false,
  looping: false,
};

function previewEditorState(): ClipEditorState {
  return {
    clips: previewEditorClips,
    categories: Array.from(
      new Set(previewEditorClips.map((clip) => clip.category).filter(Boolean)),
    ),
    selected: previewSelectedClip,
    playback: previewPlayback,
    lastError: null,
    lastNotice: null,
  };
}

export async function subscribeAudioStudioOpenEditor(
  onChange: (clipId: string) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewOpenEditorListeners.add(onChange);
    return () => {
      previewOpenEditorListeners.delete(onChange);
    };
  }
  return listen<{ clipId: string }>("audio-studio://open-editor", (event) => {
    onChange(event.payload.clipId);
  });
}

export async function subscribeAudioPlayhead(
  onChange: (state: PlaybackSnapshot) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewPlayheadListeners.add(onChange);
    return () => {
      previewPlayheadListeners.delete(onChange);
    };
  }
  return listen<PlaybackSnapshot>("audio-studio://playhead", (event) => {
    onChange(event.payload);
  });
}

export async function getAudioClipEditorState(
  query?: string,
  category?: string,
): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    const state = previewEditorState();
    const needle = query?.trim().toLowerCase();
    return {
      ...state,
      clips: state.clips.filter((clip) => {
        const matchesQuery = !needle
          ? true
          : clip.name.toLowerCase().includes(needle) ||
            clip.description.toLowerCase().includes(needle);
        const matchesCategory = !category ? true : clip.category === category;
        return matchesQuery && matchesCategory;
      }),
    };
  }
  return call<ClipEditorState>("get_audio_clip_editor_state", { query, category });
}

export async function selectAudioClip(clipId: string): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    previewSelectedClip = previewEditorClips.find((clip) => clip.id === clipId) ?? null;
    previewPlayback = {
      ...previewPlayback,
      durationSeconds: previewSelectedClip?.durationSeconds ?? 0,
      positionSeconds: 0,
      status: "stopped",
    };
    return previewEditorState();
  }
  return call<ClipEditorState>("select_audio_clip", { clipId });
}

export async function importAudioClip(): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    throw new Error("Import is available in the desktop app.");
  }
  return call<ClipEditorState>("import_audio_clip");
}

export async function updateAudioClipMeta(
  clipId: string,
  fields: { name?: string; description?: string; category?: string },
): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    previewEditorClips = previewEditorClips.map((clip) =>
      clip.id === clipId ? { ...clip, ...fields } : clip,
    );
    if (previewSelectedClip?.id === clipId) {
      previewSelectedClip = { ...previewSelectedClip, ...fields };
    }
    return previewEditorState();
  }
  return call<ClipEditorState>("update_audio_clip_meta", { clipId, ...fields });
}

export async function updateAudioClipRecipe(
  clipId: string,
  recipe: EditRecipe,
): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    previewEditorClips = previewEditorClips.map((clip) =>
      clip.id === clipId ? { ...clip, editRecipe: recipe } : clip,
    );
    if (previewSelectedClip?.id === clipId) {
      previewSelectedClip = { ...previewSelectedClip, editRecipe: recipe };
    }
    return previewEditorState();
  }
  return call<ClipEditorState>("update_audio_clip_recipe", { clipId, recipe });
}

export async function saveAudioClip(clipId: string): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    return previewEditorState();
  }
  return call<ClipEditorState>("save_audio_clip", { clipId });
}

export async function saveAudioClipAs(clipId: string, name: string): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    return previewEditorState();
  }
  return call<ClipEditorState>("save_audio_clip_as", { clipId, name });
}

export async function splitAudioClip(clipId: string, atSeconds: number): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    return previewEditorState();
  }
  return call<ClipEditorState>("split_audio_clip", { clipId, atSeconds });
}

export async function deleteAudioClip(clipId: string): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    previewEditorClips = previewEditorClips.filter((clip) => clip.id !== clipId);
    if (previewSelectedClip?.id === clipId) {
      previewSelectedClip = previewEditorClips[0] ?? null;
    }
    return previewEditorState();
  }
  return call<ClipEditorState>("delete_audio_clip", { clipId });
}

export async function exportAudioClip(clipId: string, format: "wav" | "ogg"): Promise<string> {
  if (!isTauriRuntime()) {
    throw new Error("Export is available in the desktop app.");
  }
  return call<string>("export_audio_clip", { clipId, format });
}

export async function getAudioWaveform(
  clipId: string,
  startSeconds: number,
  endSeconds: number,
  buckets: number,
): Promise<WaveformView> {
  if (!isTauriRuntime()) {
    const peaks = Array.from({ length: Math.max(8, buckets) }, (_, index) => {
      const wave = Math.sin(index / 3) * 0.6;
      return { min: -Math.abs(wave), max: Math.abs(wave) };
    });
    return {
      clipId,
      durationSeconds: previewSelectedClip?.durationSeconds ?? 1,
      frames: 48_000,
      peaks,
    };
  }
  return call<WaveformView>("get_audio_waveform", {
    clipId,
    startSeconds,
    endSeconds,
    buckets,
  });
}

export async function playAudioPreview(): Promise<PlaybackSnapshot> {
  if (!isTauriRuntime()) {
    previewPlayback = { ...previewPlayback, status: "playing" };
    return previewPlayback;
  }
  return call<PlaybackSnapshot>("play_audio_preview");
}

export async function pauseAudioPreview(): Promise<PlaybackSnapshot> {
  if (!isTauriRuntime()) {
    previewPlayback = { ...previewPlayback, status: "paused" };
    return previewPlayback;
  }
  return call<PlaybackSnapshot>("pause_audio_preview");
}

export async function stopAudioPreview(): Promise<PlaybackSnapshot> {
  if (!isTauriRuntime()) {
    previewPlayback = { ...previewPlayback, status: "stopped", positionSeconds: 0 };
    return previewPlayback;
  }
  return call<PlaybackSnapshot>("stop_audio_preview");
}

export async function seekAudioPreview(seconds: number): Promise<PlaybackSnapshot> {
  if (!isTauriRuntime()) {
    previewPlayback = { ...previewPlayback, positionSeconds: seconds };
    return previewPlayback;
  }
  return call<PlaybackSnapshot>("seek_audio_preview", { seconds });
}

export async function setAudioPreviewSelection(
  start: number | null,
  end: number | null,
): Promise<PlaybackSnapshot> {
  if (!isTauriRuntime()) {
    previewPlayback = { ...previewPlayback, selectionStart: start, selectionEnd: end };
    return previewPlayback;
  }
  return call<PlaybackSnapshot>("set_audio_preview_selection", { start, end });
}

export async function setAudioPreviewLoop(looping: boolean): Promise<PlaybackSnapshot> {
  if (!isTauriRuntime()) {
    previewPlayback = { ...previewPlayback, looping };
    return previewPlayback;
  }
  return call<PlaybackSnapshot>("set_audio_preview_loop", { looping });
}

export async function previewAudioSelection(): Promise<PlaybackSnapshot> {
  if (!isTauriRuntime()) {
    previewPlayback = {
      ...previewPlayback,
      status: "playing",
      previewSelection: true,
      positionSeconds: previewPlayback.selectionStart ?? 0,
    };
    return previewPlayback;
  }
  return call<PlaybackSnapshot>("preview_audio_selection");
}

const previewSoundboardListeners = new Set<(state: SoundboardState) => void>();
const previewMixerListeners = new Set<(state: AudioMixerState) => void>();
const previewMixerMeterListeners = new Set<(meters: AudioMixerMeters) => void>();
let previewMixerStatus: AudioMixerState["status"] = "stopped";
let previewMixerControls: AudioMixerControls = { ...DEFAULT_AUDIO_MIXER_CONTROLS };
let previewMixerMeters: AudioMixerMeters = { ...EMPTY_AUDIO_MIXER_METERS };
let previewMixerNotice: string | null = null;
let previewMixerTimer: number | null = null;
const previewSoundboardPlaybackListeners = new Set<(state: SoundboardPlaybackSnapshot) => void>();
let previewSoundboardPages: SoundboardState["pages"] = [{ id: "preview-page", name: "Main", sortOrder: 0 }];
let previewSoundboardButtons: SoundboardState["buttons"] = [];
let previewSoundboardSettings: SoundboardSettings = { ...DEFAULT_SOUNDBOARD_SETTINGS };
let previewSoundboardPlayback: SoundboardPlaybackSnapshot = {
  voices: [],
  masterVolume: 1,
  overlapMode: "allowOverlap",
  activeVoiceCount: 0,
};

function previewSoundboardState(): SoundboardState {
  return {
    pages: previewSoundboardPages,
    buttons: previewSoundboardButtons.map((button) => {
      const clip = previewEditorClips.find((entry) => entry.id === button.clipId);
      return {
        ...button,
        clipName: clip?.name ?? button.clipName,
        missing: clip ? clip.missing : true,
      };
    }),
    settings: previewSoundboardSettings,
    playback: previewSoundboardPlayback,
    clips: previewEditorClips,
    renderDevices: previewStudioState().renderDevices,
    lastError: null,
    lastNotice: null,
    stopAllHotkeyError: null,
  };
}

function emitPreviewSoundboard(state: SoundboardState = previewSoundboardState()) {
  for (const listener of previewSoundboardListeners) {
    listener(state);
  }
  return state;
}

export async function getSoundboardState(query?: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    const state = previewSoundboardState();
    const needle = query?.trim().toLowerCase();
    if (!needle) {
      return state;
    }
    return {
      ...state,
      buttons: state.buttons.filter(
        (button) =>
          button.name.toLowerCase().includes(needle) ||
          (button.clipName ?? "").toLowerCase().includes(needle),
      ),
    };
  }
  return call<SoundboardState>("get_soundboard_state", { query });
}

export async function createSoundboardPage(name: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardPages = [
      ...previewSoundboardPages,
      { id: `page-${Date.now()}`, name, sortOrder: previewSoundboardPages.length },
    ];
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("create_soundboard_page", { name });
}

export async function renameSoundboardPage(pageId: string, name: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardPages = previewSoundboardPages.map((page) =>
      page.id === pageId ? { ...page, name } : page,
    );
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("rename_soundboard_page", { pageId, name });
}

export async function deleteSoundboardPage(pageId: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    if (previewSoundboardPages.length <= 1) {
      throw new Error("The last soundboard page cannot be deleted.");
    }
    previewSoundboardPages = previewSoundboardPages.filter((page) => page.id !== pageId);
    previewSoundboardButtons = previewSoundboardButtons.filter((button) => button.pageId !== pageId);
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("delete_soundboard_page", { pageId });
}

export async function createSoundboardButton(draft: SoundboardButtonDraft): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    const clip = previewEditorClips.find((entry) => entry.id === draft.clipId);
    previewSoundboardButtons = [
      ...previewSoundboardButtons,
      {
        id: `btn-${Date.now()}`,
        pageId: draft.pageId ?? previewSoundboardPages[0]?.id ?? "preview-page",
        name: draft.name ?? clip?.name ?? "Sound",
        color: draft.color ?? "#0078d4",
        icon: draft.icon ?? null,
        clipId: draft.clipId ?? "",
        hotkey: draft.hotkey ?? null,
        volume: draft.volume ?? 1,
        loopEnabled: draft.loopEnabled ?? false,
        overlapMode: draft.overlapMode ?? null,
        sortOrder: previewSoundboardButtons.length,
        clipName: clip?.name ?? null,
        missing: !clip || clip.missing,
        hotkeyError: null,
      },
    ];
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("create_soundboard_button", { draft });
}

export async function updateSoundboardButton(
  buttonId: string,
  draft: SoundboardButtonDraft,
): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardButtons = previewSoundboardButtons.map((button) =>
      button.id === buttonId
        ? {
            ...button,
            ...draft,
            pageId: draft.pageId ?? button.pageId,
            name: draft.name ?? button.name,
            color: draft.color ?? button.color,
            icon: draft.icon === undefined ? button.icon : draft.icon,
            clipId: draft.clipId ?? button.clipId,
            hotkey: draft.hotkey === undefined ? button.hotkey : draft.hotkey,
            volume: draft.volume ?? button.volume,
            loopEnabled: draft.loopEnabled ?? button.loopEnabled,
            overlapMode: draft.overlapMode === undefined ? button.overlapMode : draft.overlapMode,
          }
        : button,
    );
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("update_soundboard_button", { buttonId, draft });
}

export async function deleteSoundboardButton(buttonId: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardButtons = previewSoundboardButtons.filter((button) => button.id !== buttonId);
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("delete_soundboard_button", { buttonId });
}

export async function addClipToSoundboard(clipId: string, pageId?: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    const clip = previewEditorClips.find((entry) => entry.id === clipId);
    return createSoundboardButton({
      clipId,
      pageId,
      name: clip?.name,
    });
  }
  return call<SoundboardState>("add_clip_to_soundboard", { clipId, pageId });
}

export async function updateSoundboardSettings(
  settings: SoundboardSettings,
): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardSettings = settings;
    previewSoundboardPlayback = {
      ...previewSoundboardPlayback,
      masterVolume: settings.masterVolume,
      overlapMode: settings.overlapMode,
    };
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("update_soundboard_settings", { settings });
}

export async function playSoundboardButton(buttonId: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    const button = previewSoundboardButtons.find((entry) => entry.id === buttonId);
    if (!button || button.missing) {
      throw new Error("This button's audio file is missing.");
    }
    previewSoundboardPlayback = {
      ...previewSoundboardPlayback,
      voices: [
        ...previewSoundboardPlayback.voices.filter((voice) => voice.buttonId !== buttonId),
        {
          voiceId: Date.now(),
          buttonId,
          clipId: button.clipId,
          status: "playing",
          looping: button.loopEnabled,
          volume: button.volume,
          positionSeconds: 0,
          durationSeconds: 1,
          progress: 0,
        },
      ],
      activeVoiceCount: 1,
    };
    for (const listener of previewSoundboardPlaybackListeners) {
      listener(previewSoundboardPlayback);
    }
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("play_soundboard_button", { buttonId });
}

export async function stopSoundboardButton(buttonId: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardPlayback = {
      ...previewSoundboardPlayback,
      voices: previewSoundboardPlayback.voices.filter((voice) => voice.buttonId !== buttonId),
      activeVoiceCount: previewSoundboardPlayback.voices.filter((voice) => voice.buttonId !== buttonId)
        .length,
    };
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("stop_soundboard_button", { buttonId });
}

export async function pauseSoundboardButton(buttonId: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardPlayback = {
      ...previewSoundboardPlayback,
      voices: previewSoundboardPlayback.voices.map((voice) =>
        voice.buttonId === buttonId ? { ...voice, status: "paused" } : voice,
      ),
    };
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("pause_soundboard_button", { buttonId });
}

export async function resumeSoundboardButton(buttonId: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardPlayback = {
      ...previewSoundboardPlayback,
      voices: previewSoundboardPlayback.voices.map((voice) =>
        voice.buttonId === buttonId ? { ...voice, status: "playing" } : voice,
      ),
    };
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("resume_soundboard_button", { buttonId });
}

export async function restartSoundboardButton(buttonId: string): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardPlayback = {
      ...previewSoundboardPlayback,
      voices: previewSoundboardPlayback.voices.map((voice) =>
        voice.buttonId === buttonId ? { ...voice, positionSeconds: 0, progress: 0, status: "playing" } : voice,
      ),
    };
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("restart_soundboard_button", { buttonId });
}

export async function setSoundboardButtonLoop(
  buttonId: string,
  looping: boolean,
): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardButtons = previewSoundboardButtons.map((button) =>
      button.id === buttonId ? { ...button, loopEnabled: looping } : button,
    );
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("set_soundboard_button_loop", { buttonId, looping });
}

export async function stopAllSoundboard(): Promise<SoundboardState> {
  if (!isTauriRuntime()) {
    previewSoundboardPlayback = {
      ...previewSoundboardPlayback,
      voices: [],
      activeVoiceCount: 0,
    };
    return emitPreviewSoundboard();
  }
  return call<SoundboardState>("stop_all_soundboard");
}

function previewMixerFeedback(): AudioMixerState["feedback"] {
  if (!previewMixerControls.monitorEnabled) {
    return { blocked: false, warning: null };
  }
  if (previewMixerControls.monitorMode === "fullMix" && !previewMixerControls.micMuted) {
    return {
      blocked: false,
      warning:
        "Monitoring the live microphone to a physical output can cause feedback. Use headphones, mute the mic, or switch monitoring to Soundboard Only.",
    };
  }
  return { blocked: false, warning: null };
}

function previewMixerState(): AudioMixerState {
  return {
    status: previewMixerStatus,
    controls: { ...previewMixerControls },
    meters: {
      mic: { ...previewMixerMeters.mic },
      soundboard: { ...previewMixerMeters.soundboard },
      master: { ...previewMixerMeters.master },
    },
    feedback: previewMixerFeedback(),
    captureDevices: [
      {
        id: "preview-mic",
        name: "Preview Microphone",
        flow: "capture",
        isDefault: true,
        isAvailable: true,
      },
    ],
    renderDevices: previewDevices.map((device) => ({
      id: device.id,
      name: device.name,
      flow: "render" as const,
      isDefault: device.isDefault,
      isAvailable: device.isAvailable,
    })),
    lastError: null,
    lastNotice: previewMixerNotice,
  };
}

function emitPreviewMixer(state: AudioMixerState = previewMixerState()) {
  for (const listener of previewMixerListeners) {
    listener(state);
  }
  return state;
}

function startPreviewMixerTimer() {
  if (previewMixerTimer != null) {
    return;
  }
  previewMixerTimer = window.setInterval(() => {
    if (previewMixerStatus !== "running") {
      return;
    }
    const wobble = 0.15 + Math.random() * 0.25;
    previewMixerMeters = {
      mic: {
        peak: previewMixerControls.micMuted ? 0 : wobble * previewMixerControls.micVolume,
        rms: previewMixerControls.micMuted ? 0 : wobble * 0.6 * previewMixerControls.micVolume,
        clipped: false,
      },
      soundboard: {
        peak: previewMixerControls.soundboardMuted
          ? 0
          : wobble * 0.8 * previewMixerControls.soundboardVolume,
        rms: previewMixerControls.soundboardMuted
          ? 0
          : wobble * 0.4 * previewMixerControls.soundboardVolume,
        clipped: false,
      },
      master: {
        peak: previewMixerControls.masterMuted ? 0 : wobble * previewMixerControls.masterVolume,
        rms: previewMixerControls.masterMuted ? 0 : wobble * 0.5 * previewMixerControls.masterVolume,
        clipped: false,
      },
    };
    for (const listener of previewMixerMeterListeners) {
      listener(previewMixerMeters);
    }
  }, 33);
}

function stopPreviewMixerTimer() {
  if (previewMixerTimer != null) {
    window.clearInterval(previewMixerTimer);
    previewMixerTimer = null;
  }
  previewMixerMeters = { ...EMPTY_AUDIO_MIXER_METERS };
}

export async function getAudioMixerState(): Promise<AudioMixerState> {
  if (!isTauriRuntime()) {
    return previewMixerState();
  }
  return call<AudioMixerState>("get_audio_mixer_state");
}

export async function startAudioMixer(): Promise<AudioMixerState> {
  if (!isTauriRuntime()) {
    previewMixerStatus = "running";
    previewMixerNotice = "Mixer started.";
    startPreviewMixerTimer();
    return emitPreviewMixer();
  }
  return call<AudioMixerState>("start_audio_mixer");
}

export async function stopAudioMixer(): Promise<AudioMixerState> {
  if (!isTauriRuntime()) {
    previewMixerStatus = "stopped";
    previewMixerNotice = "Mixer stopped.";
    stopPreviewMixerTimer();
    return emitPreviewMixer();
  }
  return call<AudioMixerState>("stop_audio_mixer");
}

export async function updateAudioMixerControls(
  controls: AudioMixerControls,
): Promise<AudioMixerState> {
  if (!isTauriRuntime()) {
    previewMixerControls = { ...controls };
    previewMixerNotice = "Mixer settings saved.";
    return emitPreviewMixer();
  }
  return call<AudioMixerState>("update_audio_mixer_controls", { controls });
}

export async function clearAudioMixerClips(): Promise<AudioMixerState> {
  if (!isTauriRuntime()) {
    previewMixerMeters = {
      mic: { ...previewMixerMeters.mic, clipped: false },
      soundboard: { ...previewMixerMeters.soundboard, clipped: false },
      master: { ...previewMixerMeters.master, clipped: false },
    };
    return emitPreviewMixer();
  }
  return call<AudioMixerState>("clear_audio_mixer_clips");
}

export async function refreshAudioMixerDevices(): Promise<AudioMixerState> {
  if (!isTauriRuntime()) {
    return emitPreviewMixer();
  }
  return call<AudioMixerState>("refresh_audio_mixer_devices");
}

export async function subscribeAudioMixer(
  onChange: (state: AudioMixerState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewMixerListeners.add(onChange);
    return () => {
      previewMixerListeners.delete(onChange);
    };
  }
  return listen<AudioMixerState>("audio-studio://mixer", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeAudioMixerMeters(
  onChange: (meters: AudioMixerMeters) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewMixerMeterListeners.add(onChange);
    return () => {
      previewMixerMeterListeners.delete(onChange);
    };
  }
  return listen<AudioMixerMeters>("audio-studio://mixer-meters", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeAudioMixerStatus(
  onChange: (status: string) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  return listen<string>("audio-studio://mixer-status", (event) => {
    onChange(event.payload);
  });
}

const previewVirtualMicListeners = new Set<(state: AudioVirtualMicState) => void>();
const previewVirtualMicMeterListeners = new Set<(meter: AudioMixerChannelMeter) => void>();
let previewVirtualMicSettings: VirtualMicSettings = { ...DEFAULT_VIRTUAL_MIC_SETTINGS };
let previewVirtualMicMeter: AudioMixerChannelMeter = { ...EMPTY_VIRTUAL_MIC_METER };
let previewVirtualMicNotice: string | null = null;
let previewVirtualMicTimer: number | null = null;

function previewVirtualMicState(): AudioVirtualMicState {
  const enabled = previewVirtualMicSettings.enabled;
  return {
    status: enabled ? "installedNotConnected" : "notInstalled",
    statusLabel: enabled ? "Installed but Not Connected" : "Not Installed",
    settings: { ...previewVirtualMicSettings },
    meter: { ...previewVirtualMicMeter },
    cables: [],
    renderDevices: previewDevices.map((device) => ({
      id: device.id,
      name: device.name,
      flow: "render" as const,
      isDefault: device.isDefault,
      isAvailable: device.isAvailable,
    })),
    captureDevices: [
      {
        id: "preview-mic",
        name: "Preview Microphone",
        flow: "capture",
        isDefault: true,
        isAvailable: true,
      },
    ],
    captureHint: "CABLE Output",
    deviceSampleRate: null,
    mismatchWarning: null,
    feedbackWarning: null,
    mixerRunning: previewMixerStatus === "running",
    mixerStatus: previewMixerStatus,
    downloadUrl: "https://vb-audio.com/Cable/",
    lastError: null,
    lastNotice: previewVirtualMicNotice,
  };
}

function emitPreviewVirtualMic(state: AudioVirtualMicState = previewVirtualMicState()) {
  for (const listener of previewVirtualMicListeners) {
    listener(state);
  }
  return state;
}

function startPreviewVirtualMicTimer() {
  if (previewVirtualMicTimer != null) {
    return;
  }
  previewVirtualMicTimer = window.setInterval(() => {
    if (!previewVirtualMicSettings.enabled) {
      return;
    }
    const wobble = previewMixerStatus === "running" ? 0.12 + Math.random() * 0.2 : 0;
    previewVirtualMicMeter = {
      peak: wobble,
      rms: wobble * 0.55,
      clipped: false,
    };
    for (const listener of previewVirtualMicMeterListeners) {
      listener(previewVirtualMicMeter);
    }
  }, 33);
}

function stopPreviewVirtualMicTimer() {
  if (previewVirtualMicTimer != null) {
    window.clearInterval(previewVirtualMicTimer);
    previewVirtualMicTimer = null;
  }
  previewVirtualMicMeter = { ...EMPTY_VIRTUAL_MIC_METER };
}

export async function getAudioVirtualMicState(): Promise<AudioVirtualMicState> {
  if (!isTauriRuntime()) {
    return previewVirtualMicState();
  }
  return call<AudioVirtualMicState>("get_audio_virtual_mic_state");
}

export async function updateAudioVirtualMicSettings(
  settings: VirtualMicSettings,
): Promise<AudioVirtualMicState> {
  if (!isTauriRuntime()) {
    previewVirtualMicSettings = { ...settings };
    previewVirtualMicNotice = "Virtual microphone settings saved.";
    if (settings.enabled) {
      startPreviewVirtualMicTimer();
    } else {
      stopPreviewVirtualMicTimer();
    }
    return emitPreviewVirtualMic();
  }
  return call<AudioVirtualMicState>("update_audio_virtual_mic_settings", { settings });
}

export async function reconnectAudioVirtualMic(): Promise<AudioVirtualMicState> {
  if (!isTauriRuntime()) {
    previewVirtualMicNotice = "Virtual microphone reconnect attempted.";
    return emitPreviewVirtualMic();
  }
  return call<AudioVirtualMicState>("reconnect_audio_virtual_mic");
}

export async function refreshAudioVirtualMicDevices(): Promise<AudioVirtualMicState> {
  if (!isTauriRuntime()) {
    return emitPreviewVirtualMic();
  }
  return call<AudioVirtualMicState>("refresh_audio_virtual_mic_devices");
}

export async function subscribeAudioVirtualMic(
  onChange: (state: AudioVirtualMicState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewVirtualMicListeners.add(onChange);
    return () => {
      previewVirtualMicListeners.delete(onChange);
    };
  }
  return listen<AudioVirtualMicState>("audio-studio://virtual-mic", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeAudioVirtualMicMeter(
  onChange: (meter: AudioMixerChannelMeter) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewVirtualMicMeterListeners.add(onChange);
    return () => {
      previewVirtualMicMeterListeners.delete(onChange);
    };
  }
  return listen<AudioMixerChannelMeter>("audio-studio://virtual-mic-meter", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeAudioVirtualMicStatus(
  onChange: (status: string) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  return listen<string>("audio-studio://virtual-mic-status", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeSoundboard(
  onChange: (state: SoundboardState) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewSoundboardListeners.add(onChange);
    return () => {
      previewSoundboardListeners.delete(onChange);
    };
  }
  return listen<SoundboardState>("audio-studio://soundboard", (event) => {
    onChange(event.payload);
  });
}

export async function subscribeSoundboardPlayback(
  onChange: (state: SoundboardPlaybackSnapshot) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    previewSoundboardPlaybackListeners.add(onChange);
    return () => {
      previewSoundboardPlaybackListeners.delete(onChange);
    };
  }
  return listen<SoundboardPlaybackSnapshot>("audio-studio://soundboard-playback", (event) => {
    onChange(event.payload);
  });
}

export async function normalizeAudioClipGain(clipId: string): Promise<ClipEditorState> {
  if (!isTauriRuntime()) {
    return previewEditorState();
  }
  return call<ClipEditorState>("normalize_audio_clip_gain", { clipId });
}

export async function cancelAudioClipRender(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  await call("cancel_audio_clip_render");
}

export async function getAudioSettingsOverview(): Promise<AudioSettingsOverview> {
  if (!isTauriRuntime()) {
    return {
      settings: previewStudioSettings(),
      storageFolder: "(browser preview)",
      hotkeys: [
        {
          action: "Save Instant Replay",
          shortcut: previewStudioSettings().saveReplayHotkey,
          enabled: previewStudioSettings().saveReplayHotkeyEnabled,
          conflict: null,
        },
      ],
      compactSoundboardOpen: false,
    };
  }
  return call<AudioSettingsOverview>("get_audio_settings_overview");
}

export async function openAudioStudioFolder(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  await call("open_audio_studio_folder");
}

export async function openCompactSoundboard(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  await call("open_compact_soundboard");
}

export async function closeCompactSoundboard(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  await call("close_compact_soundboard");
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

function previewStudioSettings(): AudioStudioSettings {
  const stored = memoryModuleSettings["audio-studio"] ?? defaultsFor("audio-studio");
  const mode = stored.captureMode;
  return {
    bufferDurationSeconds:
      Number(stored.bufferDurationSeconds ?? DEFAULT_AUDIO_STUDIO_SETTINGS.bufferDurationSeconds) ||
      DEFAULT_AUDIO_STUDIO_SETTINGS.bufferDurationSeconds,
    captureMode:
      mode === "application" || mode === "microphone" || mode === "systemOutput"
        ? mode
        : DEFAULT_AUDIO_STUDIO_SETTINGS.captureMode,
    captureDeviceId: (stored.captureDeviceId as string | null) ?? null,
    captureProcessId: (stored.captureProcessId as number | null) ?? null,
    followDefaultDevice:
      (stored.followDefaultDevice as boolean | undefined) ??
      DEFAULT_AUDIO_STUDIO_SETTINGS.followDefaultDevice,
    saveReplayHotkey:
      (stored.saveReplayHotkey as string | undefined) ??
      DEFAULT_AUDIO_STUDIO_SETTINGS.saveReplayHotkey,
    saveReplayHotkeyEnabled:
      (stored.saveReplayHotkeyEnabled as boolean | undefined) ??
      DEFAULT_AUDIO_STUDIO_SETTINGS.saveReplayHotkeyEnabled,
    autoOpenEditorOnSave:
      (stored.autoOpenEditorOnSave as boolean | undefined) ??
      DEFAULT_AUDIO_STUDIO_SETTINGS.autoOpenEditorOnSave,
    defaultExportFormat:
      stored.defaultExportFormat === "ogg" ? "ogg" : DEFAULT_AUDIO_STUDIO_SETTINGS.defaultExportFormat,
  };
}

function previewStudioState(): AudioStudioState {
  const settings = previewStudioSettings();
  return {
    settings,
    captureStatus: previewStudioStatus,
    bufferFill: previewStudioFill,
    bufferSeconds: previewStudioSeconds,
    renderDevices: previewDevices.map((device) => ({
      id: device.id,
      name: device.name,
      flow: "render" as const,
      isDefault: device.isDefault,
      isAvailable: device.isAvailable,
    })),
    captureDevices: [
      {
        id: "preview-mic",
        name: "Preview Microphone",
        flow: "capture",
        isDefault: true,
        isAvailable: true,
      },
    ],
    apps: [{ pid: 4242, name: "Preview Player", exe: "preview-player.exe", sessionPids: [4242] }],
    recordings: previewStudioRecordings,
    lastError: null,
    lastNotice: previewStudioNotice,
    lastSaved: previewStudioSaved,
    lastSavedClipId: previewStudioSaved?.id ?? null,
    openEditorClipId:
      settings.autoOpenEditorOnSave && previewStudioSaved?.id ? previewStudioSaved.id : null,
    shortcutRegistered: settings.saveReplayHotkeyEnabled,
    shortcutError: null,
  };
}

function emitPreviewStudioState(state: AudioStudioState = previewStudioState()) {
  for (const listener of previewStudioListeners) {
    listener(state);
  }
}

function emitAndReturnStudio(): AudioStudioState {
  const state = previewStudioState();
  emitPreviewStudioState(state);
  return state;
}

function startPreviewStudioTimer() {
  if (previewStudioTimer != null) {
    return;
  }
  previewStudioTimer = window.setInterval(() => {
    if (previewStudioStatus !== "capturing") {
      return;
    }
    const duration = previewStudioSettings().bufferDurationSeconds;
    previewStudioSeconds = Math.min(duration, previewStudioSeconds + 0.25);
    previewStudioFill = duration === 0 ? 0 : previewStudioSeconds / duration;
    emitPreviewStudioState();
  }, 250);
}

function stopPreviewStudioTimer() {
  if (previewStudioTimer != null) {
    window.clearInterval(previewStudioTimer);
    previewStudioTimer = null;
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
