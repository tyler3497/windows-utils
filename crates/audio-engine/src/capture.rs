//! Capture session control shared by mock and WASAPI backends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use parking_lot::Mutex;
use tracing::{info, warn};

use crate::error::{EngineError, EngineResult};
use crate::mock::MockAudioEngine;
use crate::ring::RollingBuffer;
use crate::types::CaptureSource;

/// Live capture status reported to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureStatus {
    Idle,
    Capturing,
    Paused,
    Recovering,
    Error,
}

struct ActiveCapture {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

/// Owns the capture thread and rolling buffer.
pub struct CaptureEngine {
    buffer: Arc<RollingBuffer>,
    source: Mutex<CaptureSource>,
    active: Mutex<Option<ActiveCapture>>,
    status: Mutex<CaptureStatus>,
    last_error: Mutex<Option<String>>,
    backend: CaptureBackend,
}

enum CaptureBackend {
    #[cfg(windows)]
    Windows,
    Mock(MockAudioEngine),
}

impl CaptureEngine {
    pub fn new(duration_secs: u32) -> EngineResult<Self> {
        let buffer = Arc::new(RollingBuffer::new(duration_secs)?);
        #[cfg(windows)]
        let backend = CaptureBackend::Windows;
        #[cfg(not(windows))]
        let backend = CaptureBackend::Mock(MockAudioEngine::new());
        Ok(Self {
            buffer,
            source: Mutex::new(CaptureSource::default()),
            active: Mutex::new(None),
            status: Mutex::new(CaptureStatus::Idle),
            last_error: Mutex::new(None),
            backend,
        })
    }

    pub fn mock(duration_secs: u32) -> EngineResult<Self> {
        Ok(Self {
            buffer: Arc::new(RollingBuffer::new(duration_secs)?),
            source: Mutex::new(CaptureSource::default()),
            active: Mutex::new(None),
            status: Mutex::new(CaptureStatus::Idle),
            last_error: Mutex::new(None),
            backend: CaptureBackend::Mock(MockAudioEngine::new()),
        })
    }

    pub fn buffer(&self) -> &Arc<RollingBuffer> {
        &self.buffer
    }

    pub fn source(&self) -> CaptureSource {
        self.source.lock().clone()
    }

    pub fn status(&self) -> CaptureStatus {
        *self.status.lock()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    pub fn set_source(&self, source: CaptureSource) -> EngineResult<()> {
        if *self.source.lock() == source {
            return Ok(());
        }
        let was_running = self.active.lock().is_some();
        if was_running {
            self.stop()?;
        }
        *self.source.lock() = source;
        if was_running {
            self.start()?;
        }
        Ok(())
    }

    pub fn start(&self) -> EngineResult<()> {
        if self.active.lock().is_some() {
            return Ok(());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let source = self.source.lock().clone();
        let buffer = Arc::clone(&self.buffer);
        let join = match &self.backend {
            #[cfg(windows)]
            CaptureBackend::Windows => crate::windows_backend::spawn_capture(
                source,
                Arc::clone(&buffer),
                Arc::clone(&stop),
                Arc::clone(&paused),
            )?,
            CaptureBackend::Mock(mock) => mock.start_capture(
                &source,
                Arc::clone(&buffer),
                Arc::clone(&stop),
                Arc::clone(&paused),
            )?,
        };
        *self.active.lock() = Some(ActiveCapture {
            stop,
            paused,
            join: Some(join),
        });
        *self.status.lock() = CaptureStatus::Capturing;
        *self.last_error.lock() = None;
        info!("audio capture started");
        Ok(())
    }

    pub fn stop(&self) -> EngineResult<()> {
        if let Some(mut active) = self.active.lock().take() {
            active.stop.store(true, Ordering::Release);
            if let Some(join) = active.join.take() {
                if let Err(err) = join.join() {
                    warn!("capture thread panicked: {err:?}");
                }
            }
        }
        *self.status.lock() = CaptureStatus::Idle;
        info!("audio capture stopped");
        Ok(())
    }

    pub fn pause(&self) -> EngineResult<()> {
        let active = self.active.lock();
        let Some(active) = active.as_ref() else {
            return Err(EngineError::Message(
                "Capture is not running, so it cannot be paused.".into(),
            ));
        };
        active.paused.store(true, Ordering::Release);
        *self.status.lock() = CaptureStatus::Paused;
        Ok(())
    }

    pub fn resume(&self) -> EngineResult<()> {
        let active = self.active.lock();
        let Some(active) = active.as_ref() else {
            return Err(EngineError::Message(
                "Capture is not running, so it cannot be resumed.".into(),
            ));
        };
        active.paused.store(false, Ordering::Release);
        *self.status.lock() = CaptureStatus::Capturing;
        Ok(())
    }

    pub fn clear(&self) {
        self.buffer.clear();
    }

    pub fn set_duration_secs(&self, duration_secs: u32) -> EngineResult<()> {
        self.buffer.set_duration_secs(duration_secs)
    }

    pub fn snapshot(&self) -> Vec<f32> {
        self.buffer.snapshot()
    }

    pub fn record_error(&self, message: impl Into<String>) {
        let message = message.into();
        *self.last_error.lock() = Some(message);
        *self.status.lock() = CaptureStatus::Error;
    }

    pub fn shutdown(&self) {
        let _ = self.stop();
    }
}

impl Drop for CaptureEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}
