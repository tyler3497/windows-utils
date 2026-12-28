use discord_profiles_service::{parse_hotkey, HotkeySlot, HotkeyStatus};

#[cfg(windows)]
use discord_profiles_service::WindowsHotkeyRuntime;

/// Module-facing hotkey runtime. Uses RegisterHotKey on Windows.
pub struct HotkeyController {
    #[cfg(windows)]
    runtime: Option<WindowsHotkeyRuntime>,
    status: HotkeyStatus,
}

impl Default for HotkeyController {
    fn default() -> Self {
        Self::new()
    }
}

impl HotkeyController {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            runtime: None,
            status: HotkeyStatus::default(),
        }
    }

    pub fn start(&mut self) -> Result<(), String> {
        #[cfg(windows)]
        {
            if self.runtime.is_none() {
                self.runtime = Some(WindowsHotkeyRuntime::start().map_err(|err| err.to_string())?);
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }

    pub fn apply(&mut self, enabled: bool, voice_isolation: &str, studio: &str) -> HotkeyStatus {
        if enabled {
            if let Err(err) = parse_hotkey(voice_isolation) {
                self.status = HotkeyStatus {
                    enabled,
                    voice_isolation: discord_profiles_service::HotkeyRegistration {
                        shortcut: voice_isolation.into(),
                        registered: false,
                        error: Some(err.to_string()),
                    },
                    studio: discord_profiles_service::HotkeyRegistration {
                        shortcut: studio.into(),
                        registered: false,
                        error: None,
                    },
                };
                return self.status.clone();
            }
        }

        #[cfg(windows)]
        {
            if let Err(err) = self.start() {
                self.status = HotkeyStatus {
                    enabled,
                    voice_isolation: discord_profiles_service::HotkeyRegistration {
                        shortcut: voice_isolation.into(),
                        registered: false,
                        error: Some(err),
                    },
                    studio: discord_profiles_service::HotkeyRegistration {
                        shortcut: studio.into(),
                        registered: false,
                        error: Some("Hotkey listener failed to start.".into()),
                    },
                };
                return self.status.clone();
            }
            if let Some(runtime) = &self.runtime {
                self.status = runtime.apply(enabled, voice_isolation, studio);
                return self.status.clone();
            }
        }

        self.status = HotkeyStatus {
            enabled,
            voice_isolation: discord_profiles_service::HotkeyRegistration {
                shortcut: voice_isolation.into(),
                registered: false,
                error: if enabled {
                    Some("Global hotkeys are only available on Windows.".into())
                } else {
                    None
                },
            },
            studio: discord_profiles_service::HotkeyRegistration {
                shortcut: studio.into(),
                registered: false,
                error: if enabled {
                    Some("Global hotkeys are only available on Windows.".into())
                } else {
                    None
                },
            },
        };
        self.status.clone()
    }

    pub fn try_recv(&self) -> Option<HotkeySlot> {
        #[cfg(windows)]
        {
            self.runtime
                .as_ref()
                .and_then(WindowsHotkeyRuntime::try_recv)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    pub fn status(&self) -> HotkeyStatus {
        self.status.clone()
    }

    pub fn shutdown(&mut self) {
        #[cfg(windows)]
        {
            if let Some(runtime) = self.runtime.take() {
                runtime.shutdown();
            }
        }
        self.status = HotkeyStatus::default();
    }
}
