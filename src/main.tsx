import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { CompactSoundboard } from "./modules/audio-studio/CompactSoundboard";
import "./index.css";

const compact = new URLSearchParams(window.location.search).get("compactSoundboard") === "1";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {compact ? <CompactSoundboard /> : <App />}
  </React.StrictMode>,
);
