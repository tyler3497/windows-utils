# Adding a module

Windows Utils builds navigation, Dashboard cards, and Settings sections from the registered module catalog. A new utility needs a Rust crate that implements `UtilityModule`, a React view, and two registration points: the Tauri host and the frontend `ModuleRegistry`.

This guide uses a **Clipboard Manager** as the example. A System Monitor would follow the same path with a different crate name, icon, and settings schema.

## What you get for free

After registration:

- The left rail lists the module under **Modules**
- Dashboard **All modules** shows a card with Ready / Unavailable status
- Favorites and recently used lists can include the module
- Settings renders a section from the module schema unless you add a custom section
- `ModuleManager` isolates init failures, and the React `ErrorBoundary` isolates view crashes

Modules must not depend on each other. Shared OS access belongs in a service crate with a trait, the same way Audio Switcher uses `AudioService`.

## 1. Create the Rust crate

From the repository root:

```powershell
cargo new crates/clipboard-manager --lib
```

Add the crate to the workspace in `Cargo.toml`:

```toml
[workspace]
members = [
    "src-tauri",
    "crates/core",
    "crates/module-api",
    "crates/audio-service",
    "crates/audio-switcher",
    "crates/youtube-service",
    "crates/youtube-player",
    "crates/audio-engine",
    "crates/audio-studio",
    "crates/clipboard-manager",
]

[workspace.dependencies]
clipboard-manager = { path = "crates/clipboard-manager" }
```

`crates/clipboard-manager/Cargo.toml`:

```toml
[package]
name = "clipboard-manager"
version.workspace = true
edition.workspace = true
license.workspace = true
authors.workspace = true
repository.workspace = true
rust-version.workspace = true

[dependencies]
module-api = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
tracing = { workspace = true }
```

Implement `UtilityModule` in `crates/clipboard-manager/src/lib.rs`:

```rust
use module_api::{
    Capability, ModuleContext, ModuleResult, ModuleSettingsSchema, SettingField, SettingKind,
    UtilityModule,
};
use serde_json::json;
use tracing::info;

pub const MODULE_ID: &str = "clipboard-manager";

const CAPABILITIES: &[Capability] = &[Capability::Settings];

pub struct ClipboardManagerModule {
    initialized: bool,
}

impl ClipboardManagerModule {
    pub fn new() -> Self {
        Self { initialized: false }
    }
}

impl Default for ClipboardManagerModule {
    fn default() -> Self {
        Self::new()
    }
}

impl UtilityModule for ClipboardManagerModule {
    fn id(&self) -> &'static str {
        MODULE_ID
    }

    fn name(&self) -> &'static str {
        "Clipboard Manager"
    }

    fn description(&self) -> &'static str {
        "Keep a short history of copied text and pin favorite snippets."
    }

    fn icon(&self) -> &'static str {
        "clipboard"
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn capabilities(&self) -> &'static [Capability] {
        CAPABILITIES
    }

    fn settings_schema(&self) -> ModuleSettingsSchema {
        ModuleSettingsSchema {
            fields: vec![
                SettingField {
                    key: "historyLimit".into(),
                    label: "History limit".into(),
                    description: "Maximum clipboard entries to keep.".into(),
                    kind: SettingKind::Integer,
                    default: json!(25),
                },
                SettingField {
                    key: "captureEnabled".into(),
                    label: "Capture clipboard changes".into(),
                    description: "Record new clipboard text while the hub is running.".into(),
                    kind: SettingKind::Boolean,
                    default: json!(true),
                },
            ],
        }
    }

    fn init(&mut self, ctx: &ModuleContext) -> ModuleResult<()> {
        let existing = ctx
            .settings()
            .get_all(MODULE_ID)
            .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;

        if existing.as_object().map(|map| map.is_empty()).unwrap_or(true) {
            if let Some(defaults) = self.settings_schema().defaults_object().as_object() {
                for (key, value) in defaults {
                    ctx.settings()
                        .set(MODULE_ID, key, value.clone())
                        .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;
                }
            }
        }

        info!(module_id = MODULE_ID, "clipboard manager initialized");
        self.initialized = true;
        Ok(())
    }

    fn shutdown(&mut self) -> ModuleResult<()> {
        self.initialized = false;
        info!(module_id = MODULE_ID, "clipboard manager shut down");
        Ok(())
    }
}
```

Keep runtime work that the UI needs (history list, pin, clear) in a controller owned by the host, the same way `AudioSwitcherController` and `YoutubePlayerController` sit beside their modules. Return `Result` from those APIs. Do not use `.unwrap()` or `.expect()` on runtime paths.

If the module needs a new OS capability, add a trait crate first and inject the implementation from `src-tauri`. Do not call Win32 APIs from the React view.

## 2. Register the module in the Tauri host

In `src-tauri/Cargo.toml`:

```toml
clipboard-manager = { workspace = true }
```

In `src-tauri/src/lib.rs`, register the module next to the existing ones **before** `init_all`:

```rust
manager.register(Box::new(AudioSwitcherModule::new(audio.clone())))?;
manager.register(Box::new(YoutubePlayerModule::new(router.clone())))?;
manager.register(Box::new(clipboard_manager::ClipboardManagerModule::new()))?;
manager.init_all(&module_ctx);
```

`init_all` catches panics and records failures. A broken Clipboard Manager still leaves Audio Switcher and YouTube Player running.

If the view needs new IPC commands:

1. Add `#[tauri::command]` functions in `src-tauri/src/commands.rs`
2. List them in the `invoke_handler` in `src-tauri/src/lib.rs`
3. Map backend errors through `CommandError` so the UI receives a message instead of a panic

## 3. Add the React view

Create `src/modules/clipboard-manager/ClipboardManagerView.tsx`:

```tsx
import { useEffect, useState } from "react";
import { EmptyState } from "../../components/EmptyState";
import { getModuleSettings } from "../../lib/ipc";
import type { ModuleViewProps } from "../registry";

export function ClipboardManagerView({ moduleId }: ModuleViewProps) {
  const [historyLimit, setHistoryLimit] = useState(25);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void getModuleSettings(moduleId)
      .then((settings) => {
        if (!cancelled) {
          setHistoryLimit(Number(settings.historyLimit ?? 25));
        }
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [moduleId]);

  return (
    <div className="stack">
      <div className="page-header">
        <h1>Clipboard Manager</h1>
        <p>Pinned snippets and a short copy history. History limit: {historyLimit}.</p>
      </div>
      {error ? (
        <div className="error-panel" role="alert">
          {error}
        </div>
      ) : (
        <EmptyState
          title="No clipboard history yet"
          description="Copy some text while capture is enabled. New entries will appear here."
        />
      )}
    </div>
  );
}
```

Register the view in `src/modules/registry.tsx`:

```tsx
import { ClipboardManagerView } from "./clipboard-manager/ClipboardManagerView";

const registry: Record<string, ComponentType<ModuleViewProps>> = {
  "audio-switcher": AudioSwitcherView,
  "youtube-player": YoutubePlayerView,
  "clipboard-manager": ClipboardManagerView,
};
```

The module id must match `UtilityModule::id()`. The shell looks up the view by that id and wraps it in `ErrorBoundary`.

If you add Tauri event listeners or timers, clean them up on unmount. Prefer `subscribeSafely` from `src/lib/subscribe.ts` so a late `listen()` promise cannot leak after navigation.

## 4. Settings

Boolean, integer, and string schema fields render automatically through `ModuleSettingsSection` in `src/views/Settings.tsx`. Device and shortcut fields need a custom section, as Audio Switcher and YouTube Player already do.

To add a custom section:

```tsx
{modules.map((module) =>
  module.id === "audio-switcher" ? (
    <AudioSwitcherSettingsSection key={module.id} />
  ) : module.id === "youtube-player" ? (
    <YoutubePlayerSettingsSection key={module.id} />
  ) : module.id === "clipboard-manager" ? (
    <ClipboardManagerSettingsSection key={module.id} />
  ) : (
    <ModuleSettingsSection
      key={module.id}
      module={module}
      schema={schemas[module.id]}
    />
  ),
)}
```

Persist values with `getModuleSettings` / `setModuleSettings`. Those commands write the module namespace in SQLite and do not touch other modules.

## 5. Optional: browser preview fallback

`src/lib/ipc.ts` contains preview catalog entries so `npm run dev` can render the shell without Tauri. Add the new module to `FALLBACK_MODULES` and `FALLBACK_SCHEMAS` if you want the browser preview to show it.

## 6. Verify

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run typecheck
npm run build
npm run tauri dev
```

Confirm:

- The module appears in the left rail, Dashboard, favorites, and Settings
- A thrown error in the React view shows the module fallback and leaves Dashboard usable
- Init failure marks the module Unavailable without blocking the other modules
- Settings survive an app restart in `%APPDATA%\WindowsUtils\settings.db`

## Checklist

- [ ] New crate implements `UtilityModule` with a unique id
- [ ] Crate added to the workspace and `src-tauri` dependencies
- [ ] Host registers the module before `init_all`
- [ ] React view registered under the same id
- [ ] Settings schema fields persist through the module namespace
- [ ] Runtime Rust code returns errors and logs with `tracing`
- [ ] Frontend listeners, timers, and subscriptions clean up on unmount
- [ ] Clippy, tests, typecheck, and the frontend build pass
