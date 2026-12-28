//! Dedicated RegisterHotKey listener. Independent of the Tauri audio-switcher shortcut plugin.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use parking_lot::Mutex;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG, WM_APP, WM_HOTKEY,
    WM_QUIT,
};

use crate::error::{DiscordServiceError, DiscordServiceResult};
use crate::hotkey_parse::parse_hotkey;
use crate::types::{HotkeyRegistration, HotkeySlot, HotkeyStatus};

const HOTKEY_ID_VOICE_ISOLATION: i32 = 0x4450_0001;
const HOTKEY_ID_STUDIO: i32 = 0x4450_0002;

enum Command {
    Apply {
        enabled: bool,
        voice_isolation: String,
        studio: String,
        reply: Sender<HotkeyStatus>,
    },
    Shutdown,
}

/// Background RegisterHotKey thread. Does not synthesize keyboard or mouse input.
pub struct WindowsHotkeyRuntime {
    commands: Sender<Command>,
    events: Mutex<Receiver<HotkeySlot>>,
    thread_id: Mutex<u32>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl WindowsHotkeyRuntime {
    pub fn start() -> DiscordServiceResult<Self> {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();

        let join = thread::Builder::new()
            .name("discord-profiles-hotkeys".into())
            .spawn(move || hotkey_thread(command_rx, event_tx, ready_tx))
            .map_err(|err| DiscordServiceError::Message(err.to_string()))?;

        let thread_id = ready_rx.recv().map_err(|err| {
            DiscordServiceError::Message(format!("hotkey thread failed to start: {err}"))
        })?;

        Ok(Self {
            commands: command_tx,
            events: Mutex::new(event_rx),
            thread_id: Mutex::new(thread_id),
            join: Mutex::new(Some(join)),
        })
    }

    pub fn apply(&self, enabled: bool, voice_isolation: &str, studio: &str) -> HotkeyStatus {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self
            .commands
            .send(Command::Apply {
                enabled,
                voice_isolation: voice_isolation.to_string(),
                studio: studio.to_string(),
                reply: reply_tx,
            })
            .is_err()
        {
            return HotkeyStatus {
                enabled,
                voice_isolation: HotkeyRegistration {
                    shortcut: voice_isolation.to_string(),
                    registered: false,
                    error: Some("Hotkey listener is not running.".into()),
                },
                studio: HotkeyRegistration {
                    shortcut: studio.to_string(),
                    registered: false,
                    error: Some("Hotkey listener is not running.".into()),
                },
            };
        }
        self.wake_thread();
        reply_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or_else(|_| HotkeyStatus {
                enabled,
                voice_isolation: HotkeyRegistration {
                    shortcut: voice_isolation.to_string(),
                    registered: false,
                    error: Some("Hotkey listener did not respond.".into()),
                },
                studio: HotkeyRegistration {
                    shortcut: studio.to_string(),
                    registered: false,
                    error: Some("Hotkey listener did not respond.".into()),
                },
            })
    }

    pub fn try_recv(&self) -> Option<HotkeySlot> {
        self.events.lock().try_recv().ok()
    }

    pub fn shutdown(&self) {
        let _ = self.commands.send(Command::Shutdown);
        self.wake_thread();
        let thread_id = *self.thread_id.lock();
        if thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(join) = self.join.lock().take() {
            let _ = join.join();
        }
    }
}

impl WindowsHotkeyRuntime {
    fn wake_thread(&self) {
        let thread_id = *self.thread_id.lock();
        if thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(thread_id, WM_APP, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for WindowsHotkeyRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn hotkey_thread(commands: Receiver<Command>, events: Sender<HotkeySlot>, ready: Sender<u32>) {
    let thread_id = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    let _ = ready.send(thread_id);

    let mut registered_voice = false;
    let mut registered_studio = false;

    loop {
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Apply {
                    enabled,
                    voice_isolation,
                    studio,
                    reply,
                } => {
                    unregister_if(registered_voice, HOTKEY_ID_VOICE_ISOLATION);
                    unregister_if(registered_studio, HOTKEY_ID_STUDIO);
                    registered_voice = false;
                    registered_studio = false;

                    let status = if !enabled {
                        HotkeyStatus {
                            enabled: false,
                            voice_isolation: HotkeyRegistration {
                                shortcut: voice_isolation,
                                registered: false,
                                error: None,
                            },
                            studio: HotkeyRegistration {
                                shortcut: studio,
                                registered: false,
                                error: None,
                            },
                        }
                    } else if voice_isolation.eq_ignore_ascii_case(&studio) {
                        let error = Some(
                            "Voice Isolation and Studio hotkeys must be different combinations."
                                .into(),
                        );
                        HotkeyStatus {
                            enabled: true,
                            voice_isolation: HotkeyRegistration {
                                shortcut: voice_isolation,
                                registered: false,
                                error: error.clone(),
                            },
                            studio: HotkeyRegistration {
                                shortcut: studio,
                                registered: false,
                                error,
                            },
                        }
                    } else {
                        let voice = register_one(HOTKEY_ID_VOICE_ISOLATION, &voice_isolation);
                        registered_voice = voice.registered;
                        let studio_reg = register_one(HOTKEY_ID_STUDIO, &studio);
                        registered_studio = studio_reg.registered;
                        HotkeyStatus {
                            enabled: true,
                            voice_isolation: voice,
                            studio: studio_reg,
                        }
                    };
                    let _ = reply.send(status);
                }
                Command::Shutdown => {
                    unregister_if(registered_voice, HOTKEY_ID_VOICE_ISOLATION);
                    unregister_if(registered_studio, HOTKEY_ID_STUDIO);
                    return;
                }
            }
        }

        let mut msg = MSG::default();
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if result.0 == 0 || result.0 == -1 {
            break;
        }
        if msg.message == WM_HOTKEY {
            match msg.wParam.0 as i32 {
                HOTKEY_ID_VOICE_ISOLATION => {
                    let _ = events.send(HotkeySlot::VoiceIsolation);
                }
                HOTKEY_ID_STUDIO => {
                    let _ = events.send(HotkeySlot::Studio);
                }
                _ => {}
            }
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unregister_if(registered_voice, HOTKEY_ID_VOICE_ISOLATION);
    unregister_if(registered_studio, HOTKEY_ID_STUDIO);
}

fn register_one(id: i32, shortcut: &str) -> HotkeyRegistration {
    match parse_hotkey(shortcut) {
        Ok(parsed) => {
            let result =
                unsafe { RegisterHotKey(None, id, HOT_KEY_MODIFIERS(parsed.modifiers), parsed.vk) };
            match result {
                Ok(()) => HotkeyRegistration {
                    shortcut: shortcut.to_string(),
                    registered: true,
                    error: None,
                },
                Err(err) => HotkeyRegistration {
                    shortcut: shortcut.to_string(),
                    registered: false,
                    error: Some(format!(
                        "Could not register shortcut '{shortcut}': {err}. It may already be used by another application."
                    )),
                },
            }
        }
        Err(err) => HotkeyRegistration {
            shortcut: shortcut.to_string(),
            registered: false,
            error: Some(err.to_string()),
        },
    }
}

fn unregister_if(registered: bool, id: i32) {
    if registered {
        unsafe {
            let _ = UnregisterHotKey(None, id);
        }
    }
}
