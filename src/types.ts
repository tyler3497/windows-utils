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

export type AudioStudioCaptureMode = "systemOutput" | "application" | "microphone";
export type AudioStudioCaptureStatus = "idle" | "capturing" | "paused" | "recovering" | "error";
export type AudioStudioDeviceFlow = "render" | "capture";

export interface AudioStudioSettings {
  bufferDurationSeconds: number;
  captureMode: AudioStudioCaptureMode;
  captureDeviceId: string | null;
  captureProcessId: number | null;
  followDefaultDevice: boolean;
  saveReplayHotkey: string;
  saveReplayHotkeyEnabled: boolean;
  autoOpenEditorOnSave: boolean;
  defaultExportFormat: "wav" | "ogg" | string;
}

export interface AudioStudioDevice {
  id: string;
  name: string;
  flow: AudioStudioDeviceFlow;
  isDefault: boolean;
  isAvailable: boolean;
}

export interface AudioStudioApp {
  pid: number;
  name: string;
  exe: string;
  sessionPids: number[];
}

export interface SavedReplay {
  id: string | null;
  filename: string;
  path: string;
  timestamp: string;
  durationSeconds: number;
  source: string;
  missing: boolean;
}

export interface CutRange {
  startSeconds: number;
  endSeconds: number;
}

export interface EditRecipe {
  trimStartSeconds: number;
  trimEndSeconds: number | null;
  cuts: CutRange[];
  gain: number;
  fadeInSeconds: number;
  fadeOutSeconds: number;
  speed: number;
  preservePitch: boolean;
  pitchSemitones: number;
  pitchCents: number;
}

export interface ClipRecord {
  id: string;
  name: string;
  description: string;
  category: string;
  sourceKind: string;
  sourceInfo: string;
  originalPath: string;
  renderedPath: string | null;
  durationSeconds: number;
  sampleRate: number;
  channels: number;
  createdAt: string;
  updatedAt: string;
  editRecipe: EditRecipe;
  missing: boolean;
  renderedDurationSeconds: number;
}

export interface PlaybackSnapshot {
  status: string;
  positionSeconds: number;
  durationSeconds: number;
  selectionStart: number | null;
  selectionEnd: number | null;
  previewSelection: boolean;
  looping: boolean;
}

export interface WaveformPeak {
  min: number;
  max: number;
}

export interface WaveformView {
  clipId: string;
  durationSeconds: number;
  frames: number;
  peaks: WaveformPeak[];
}

export interface ClipEditorState {
  clips: ClipRecord[];
  categories: string[];
  selected: ClipRecord | null;
  playback: PlaybackSnapshot;
  lastError: string | null;
  lastNotice: string | null;
}

export const DEFAULT_EDIT_RECIPE: EditRecipe = {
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
};

export interface AudioStudioState {
  settings: AudioStudioSettings;
  captureStatus: AudioStudioCaptureStatus | string;
  bufferFill: number;
  bufferSeconds: number;
  renderDevices: AudioStudioDevice[];
  captureDevices: AudioStudioDevice[];
  apps: AudioStudioApp[];
  recordings: SavedReplay[];
  lastError: string | null;
  lastNotice: string | null;
  lastSaved: SavedReplay | null;
  lastSavedClipId: string | null;
  openEditorClipId: string | null;
  shortcutRegistered: boolean;
  shortcutError: string | null;
}

export const DEFAULT_AUDIO_STUDIO_SETTINGS: AudioStudioSettings = {
  bufferDurationSeconds: 10,
  captureMode: "systemOutput",
  captureDeviceId: null,
  captureProcessId: null,
  followDefaultDevice: true,
  saveReplayHotkey: "Ctrl+Alt+R",
  saveReplayHotkeyEnabled: true,
  autoOpenEditorOnSave: false,
  defaultExportFormat: "wav",
};

export interface HotkeyOverviewItem {
  action: string;
  shortcut: string | null;
  enabled: boolean;
  conflict: string | null;
}

export interface AudioSettingsOverview {
  settings: AudioStudioSettings;
  storageFolder: string;
  hotkeys: HotkeyOverviewItem[];
  compactSoundboardOpen: boolean;
}

export type SoundboardOverlapMode = "allowOverlap" | "stopPrevious" | "preventDuplicate";

export interface SoundboardPage {
  id: string;
  name: string;
  sortOrder: number;
}

export interface SoundboardButton {
  id: string;
  pageId: string;
  name: string;
  color: string;
  icon: string | null;
  clipId: string;
  hotkey: string | null;
  volume: number;
  loopEnabled: boolean;
  overlapMode: SoundboardOverlapMode | string | null;
  sortOrder: number;
  clipName: string | null;
  missing: boolean;
  hotkeyError: string | null;
}

export interface SoundboardSettings {
  masterVolume: number;
  overlapMode: SoundboardOverlapMode | string;
  outputDeviceId: string | null;
  stopAllHotkey: string | null;
}

export interface SoundboardVoiceSnapshot {
  voiceId: number;
  buttonId: string;
  clipId: string;
  status: string;
  looping: boolean;
  volume: number;
  positionSeconds: number;
  durationSeconds: number;
  progress: number;
}

export interface SoundboardPlaybackSnapshot {
  voices: SoundboardVoiceSnapshot[];
  masterVolume: number;
  overlapMode: string;
  activeVoiceCount: number;
}

export interface SoundboardButtonDraft {
  pageId?: string;
  name?: string;
  color?: string;
  icon?: string | null;
  clipId?: string;
  hotkey?: string | null;
  volume?: number;
  loopEnabled?: boolean;
  overlapMode?: string | null;
  sortOrder?: number;
}

export interface SoundboardState {
  pages: SoundboardPage[];
  buttons: SoundboardButton[];
  settings: SoundboardSettings;
  playback: SoundboardPlaybackSnapshot;
  clips: ClipRecord[];
  renderDevices: AudioStudioDevice[];
  lastError: string | null;
  lastNotice: string | null;
  stopAllHotkeyError: string | null;
}

export const DEFAULT_SOUNDBOARD_SETTINGS: SoundboardSettings = {
  masterVolume: 1,
  overlapMode: "allowOverlap",
  outputDeviceId: null,
  stopAllHotkey: null,
};

export type AudioMixerStatus = "stopped" | "running" | "deviceDisconnected" | "error";
export type AudioMixerMonitorMode = "soundboardOnly" | "fullMix";

export interface AudioMixerChannelMeter {
  peak: number;
  rms: number;
  clipped: boolean;
}

export interface AudioMixerMeters {
  mic: AudioMixerChannelMeter;
  soundboard: AudioMixerChannelMeter;
  master: AudioMixerChannelMeter;
}

export interface AudioMixerControls {
  micDeviceId: string | null;
  micVolume: number;
  micMuted: boolean;
  soundboardVolume: number;
  soundboardMuted: boolean;
  masterVolume: number;
  masterMuted: boolean;
  limiterEnabled: boolean;
  monitorEnabled: boolean;
  monitorDeviceId: string | null;
  monitorMode: AudioMixerMonitorMode;
  monitorVolume: number;
}

export interface AudioMixerFeedback {
  blocked: boolean;
  warning: string | null;
}

export interface AudioMixerState {
  status: AudioMixerStatus | string;
  controls: AudioMixerControls;
  meters: AudioMixerMeters;
  feedback: AudioMixerFeedback;
  captureDevices: AudioStudioDevice[];
  renderDevices: AudioStudioDevice[];
  lastError: string | null;
  lastNotice: string | null;
}

export const DEFAULT_AUDIO_MIXER_CONTROLS: AudioMixerControls = {
  micDeviceId: null,
  micVolume: 1,
  micMuted: false,
  soundboardVolume: 1,
  soundboardMuted: false,
  masterVolume: 1,
  masterMuted: false,
  limiterEnabled: true,
  monitorEnabled: false,
  monitorDeviceId: null,
  monitorMode: "soundboardOnly",
  monitorVolume: 1,
};

export const EMPTY_AUDIO_MIXER_METERS: AudioMixerMeters = {
  mic: { peak: 0, rms: 0, clipped: false },
  soundboard: { peak: 0, rms: 0, clipped: false },
  master: { peak: 0, rms: 0, clipped: false },
};

export type VirtualMicStatus =
  | "notInstalled"
  | "installedNotConnected"
  | "connectedStreaming"
  | "deviceDisconnected"
  | "error";

export type VirtualMicSampleRate = "matchDevice" | "hz44100" | "hz48000";

export interface VirtualMicSettings {
  enabled: boolean;
  targetDeviceId: string | null;
  targetDeviceName: string | null;
  sampleRate: VirtualMicSampleRate | string;
}

export interface VirtualCableMatch {
  kind: string;
  renderId: string;
  renderName: string;
  captureId: string | null;
  captureName: string;
  hardwareId: string | null;
}

export interface AudioVirtualMicState {
  status: VirtualMicStatus | string;
  statusLabel: string;
  settings: VirtualMicSettings;
  meter: AudioMixerChannelMeter;
  cables: VirtualCableMatch[];
  renderDevices: AudioStudioDevice[];
  captureDevices: AudioStudioDevice[];
  captureHint: string | null;
  deviceSampleRate: number | null;
  mismatchWarning: string | null;
  feedbackWarning: string | null;
  mixerRunning: boolean;
  mixerStatus: string;
  downloadUrl: string;
  lastError: string | null;
  lastNotice: string | null;
}

export const DEFAULT_VIRTUAL_MIC_SETTINGS: VirtualMicSettings = {
  enabled: false,
  targetDeviceId: null,
  targetDeviceName: null,
  sampleRate: "matchDevice",
};

export const EMPTY_VIRTUAL_MIC_METER: AudioMixerChannelMeter = {
  peak: 0,
  rms: 0,
  clipped: false,
};

export const SOUNDBOARD_COLORS = [
  "#0078d4",
  "#0f7b0f",
  "#c42b1c",
  "#ca5010",
  "#8764b8",
  "#038387",
  "#4f6bed",
  "#881798",
];
