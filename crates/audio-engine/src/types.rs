use serde::{Deserialize, Serialize};

/// Playback (render) or recording (capture) endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceFlow {
    Render,
    Capture,
}

/// Active Windows audio endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureDevice {
    pub id: String,
    pub name: String,
    pub flow: DeviceFlow,
    pub is_default: bool,
    pub is_available: bool,
}

/// Audio-producing application grouped by executable / root process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioApp {
    pub pid: u32,
    pub name: String,
    pub exe: String,
    pub session_pids: Vec<u32>,
}

/// Instant-replay capture source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "mode")]
pub enum CaptureSource {
    #[serde(rename_all = "camelCase")]
    SystemOutput {
        device_id: Option<String>,
        follow_default: bool,
    },
    #[serde(rename_all = "camelCase")]
    Application { pid: u32 },
    #[serde(rename_all = "camelCase")]
    Microphone { device_id: Option<String> },
}

impl Default for CaptureSource {
    fn default() -> Self {
        Self::SystemOutput {
            device_id: None,
            follow_default: true,
        }
    }
}

impl CaptureSource {
    pub fn mode_key(&self) -> &'static str {
        match self {
            Self::SystemOutput { .. } => "systemOutput",
            Self::Application { .. } => "application",
            Self::Microphone { .. } => "microphone",
        }
    }
}

/// Device-graph change observed by the capture engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceChange {
    DevicesChanged,
    DefaultRenderChanged { device_id: Option<String> },
    DefaultCaptureChanged { device_id: Option<String> },
}
