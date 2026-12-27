//! YouTube URL utilities and process audio routing.
//!
//! Playback uses YouTube's official embed / IFrame API. This crate never
//! downloads media, extracts streams, or changes the Windows default device.
//! Real per-process routing uses `IAudioPolicyConfigFactory` on Windows and a
//! mock router everywhere else.

mod device_id;
mod mock;
mod router;
mod url;

#[cfg(windows)]
mod windows_backend;

use std::sync::Arc;

pub use device_id::{pack_render_endpoint, unpack_render_endpoint};
pub use mock::MockProcessAudioRouter;
pub use router::{clear_processes, route_processes, ProcessAudioRouter, RouterError, RouterResult};
pub use url::{parse_youtube_url, YoutubeUrl, YoutubeUrlError};

#[cfg(windows)]
pub use windows_backend::{
    discover_player_audio_pids, probe_factory_iid, WindowsProcessAudioRouter,
    IID_AUDIO_POLICY_CONFIG_1709, IID_AUDIO_POLICY_CONFIG_21H2, IID_AUDIO_POLICY_CONFIG_DOWNLEVEL,
};

/// Discover PIDs that own the YouTube player's audio session.
pub fn player_audio_pids() -> Vec<u32> {
    #[cfg(windows)]
    {
        discover_player_audio_pids()
    }
    #[cfg(not(windows))]
    {
        vec![std::process::id()]
    }
}

/// Construct the platform process-audio router.
pub fn create_process_audio_router() -> RouterResult<(Arc<dyn ProcessAudioRouter>, &'static str)> {
    #[cfg(windows)]
    {
        match WindowsProcessAudioRouter::new() {
            Ok(router) => Ok((Arc::new(router), "windows-audio-policy-config")),
            Err(err) => {
                tracing::error!(error = %err, "IAudioPolicyConfigFactory failed to start; using mock router");
                Ok((
                    Arc::new(MockProcessAudioRouter::accepting_any_device()),
                    "mock-fallback",
                ))
            }
        }
    }
    #[cfg(not(windows))]
    {
        Ok((
            Arc::new(MockProcessAudioRouter::accepting_any_device()),
            "mock",
        ))
    }
}
