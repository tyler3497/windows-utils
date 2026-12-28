import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App";
import { CompactSoundboard } from "./modules/audio-studio/CompactSoundboard";
import "./index.css";

function isCompactSoundboardWindow(): boolean {
  if (typeof window === "undefined") {
    return false;
  }
  if ((window as Window & { __COMPACT_SOUNDBOARD__?: boolean }).__COMPACT_SOUNDBOARD__) {
    return true;
  }
  if (new URLSearchParams(window.location.search).get("compactSoundboard") === "1") {
    return true;
  }
  try {
    return getCurrentWindow().label === "compact-soundboard";
  } catch {
    return false;
  }
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {isCompactSoundboardWindow() ? <CompactSoundboard /> : <App />}
  </React.StrictMode>,
);
