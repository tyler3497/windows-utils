import { useState, type KeyboardEvent } from "react";

interface ShortcutRecorderProps {
  id: string;
  value: string;
  disabled?: boolean;
  onChange: (shortcut: string) => void;
}

export function ShortcutRecorder({ id, value, disabled, onChange }: ShortcutRecorderProps) {
  const [recording, setRecording] = useState(false);

  return (
    <div className="shortcut-recorder">
      <input
        id={id}
        readOnly
        disabled={disabled}
        value={recording ? "Press a shortcut…" : value}
        onFocus={() => setRecording(true)}
        onBlur={() => setRecording(false)}
        onKeyDown={(event) => {
          if (!recording || disabled) {
            return;
          }
          event.preventDefault();
          if (event.key === "Escape") {
            setRecording(false);
            (event.target as HTMLInputElement).blur();
            return;
          }
          const shortcut = formatShortcut(event);
          if (shortcut) {
            onChange(shortcut);
            setRecording(false);
            (event.target as HTMLInputElement).blur();
          }
        }}
      />
      <span className="muted">
        {recording ? "Press the new combination, or Esc to cancel." : "Click the field and press a shortcut."}
      </span>
    </div>
  );
}

function formatShortcut(event: KeyboardEvent<HTMLInputElement>): string | null {
  const key = normalizeKey(event.key);
  if (!key) {
    return null;
  }
  const parts: string[] = [];
  if (event.ctrlKey || event.metaKey) parts.push("Ctrl");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey) parts.push("Shift");
  if (parts.length === 0 && key.length === 1) {
    return null;
  }
  parts.push(key);
  return parts.join("+");
}

function normalizeKey(key: string): string | null {
  if (["Control", "Shift", "Alt", "Meta"].includes(key)) {
    return null;
  }
  if (key === " ") return "Space";
  if (key.length === 1) return key.toUpperCase();
  return key;
}
