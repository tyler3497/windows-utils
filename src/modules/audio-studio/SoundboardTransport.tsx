import { Pause, Play, Repeat, RotateCcw, Square } from "lucide-react";
import { IconButton } from "../../components/IconButton";
import type { SoundboardButton, SoundboardVoiceSnapshot } from "../../types";

export function hasCustomSoundboardName(button: Pick<SoundboardButton, "name" | "clipName">): boolean {
  const clipName = button.clipName?.trim() ?? "";
  const name = button.name.trim();
  return name.length > 0 && name !== clipName;
}

export function soundboardButtonSubtitle(
  button: Pick<SoundboardButton, "name" | "clipName" | "missing" | "hotkey" | "volume">,
  options?: { includeHotkeyAndVolume?: boolean },
): string {
  if (button.missing) {
    return "Missing clip";
  }
  const parts: string[] = [];
  if (!hasCustomSoundboardName(button)) {
    parts.push(button.clipName ?? "Linked clip");
  }
  if (options?.includeHotkeyAndVolume) {
    if (button.hotkey) {
      parts.push(button.hotkey);
    }
    parts.push(`${Math.round(button.volume * 100)}%`);
  }
  return parts.join(" · ");
}

interface SoundboardTransportProps {
  voices: SoundboardVoiceSnapshot[];
  looping: boolean;
  disabled?: boolean;
  onPause: () => void;
  onResume: () => void;
  onRestart: () => void;
  onStop: () => void;
  onToggleLoop: () => void;
}

export function SoundboardTransport({
  voices,
  looping,
  disabled = false,
  onPause,
  onResume,
  onRestart,
  onStop,
  onToggleLoop,
}: SoundboardTransportProps) {
  const playing = voices.some((voice) => voice.status === "playing");
  const paused = voices.some((voice) => voice.status === "paused");
  const active = playing || paused;
  const progress = voices[0]?.progress ?? 0;

  return (
    <div className="soundboard-transport">
      <div className="buffer-track" aria-hidden="true">
        <div
          className="buffer-fill"
          style={{ width: `${Math.round((active ? progress : 0) * 100)}%` }}
        />
      </div>
      <div className="soundboard-controls">
        {paused ? (
          <IconButton
            label="Resume"
            icon={<Play size={16} />}
            disabled={disabled}
            onClick={onResume}
          />
        ) : (
          <IconButton
            label="Pause"
            icon={<Pause size={16} />}
            disabled={disabled || !playing}
            onClick={onPause}
          />
        )}
        <IconButton
          label="Restart"
          icon={<RotateCcw size={16} />}
          disabled={disabled || !active}
          onClick={onRestart}
        />
        <IconButton
          label="Stop"
          icon={<Square size={16} />}
          disabled={disabled || !active}
          onClick={onStop}
        />
        <IconButton
          label={looping ? "Loop on" : "Loop off"}
          icon={<Repeat size={16} />}
          active={looping}
          disabled={disabled}
          onClick={onToggleLoop}
        />
      </div>
    </div>
  );
}
