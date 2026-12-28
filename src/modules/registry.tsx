import type { ComponentType } from "react";
import { AudioSwitcherView } from "./audio-switcher/AudioSwitcherView";
import { DiscordProfilesView } from "./discord-profiles/DiscordProfilesView";
import { YoutubePlayerView } from "./youtube-player/YoutubePlayerView";

export interface ModuleViewProps {
  moduleId: string;
}

const registry: Record<string, ComponentType<ModuleViewProps>> = {
  "audio-switcher": AudioSwitcherView,
  "youtube-player": YoutubePlayerView,
  "discord-profiles": DiscordProfilesView,
};

export function getModuleView(moduleId: string): ComponentType<ModuleViewProps> | undefined {
  return registry[moduleId];
}

export function registeredModuleViewIds(): string[] {
  return Object.keys(registry);
}
