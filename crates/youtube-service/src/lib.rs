//! YouTube URL utilities and the process audio routing contract.
//!
//! Phase 1 provides parsing/validation plus a mock [`ProcessAudioRouter`].
//! Real per-process Windows routing (`IAudioPolicyConfigFactory`) and the
//! isolated WebView2 playback host are scheduled for Phase 3.

mod mock;
mod router;
mod url;

pub use mock::MockProcessAudioRouter;
pub use router::{ProcessAudioRouter, RouterError, RouterResult};
pub use url::{parse_youtube_url, YoutubeUrl, YoutubeUrlError};
