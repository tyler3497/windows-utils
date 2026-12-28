use std::time::{Duration, Instant};

use discord_profiles_service::{
    probe_discord_rpc, AccessibilityInspection, BackgroundProbeResult, DiagnosticLogEntry,
    DiscordDetection, DiscordServiceError, InputProfile, SafetyReport, SwitchAttempt,
};
use parking_lot::Mutex;
use tracing::{info, warn};

use crate::automation::AutomationFacade;
use crate::discord_detection::DiscordDetectionService;
use crate::verification::VerificationMonitor;

const DEBOUNCE: Duration = Duration::from_millis(400);
const MAX_LOGS: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Service(#[from] DiscordServiceError),
}

pub type ProfileResult<T> = Result<T, ProfileError>;

/// Result of one gated profile operation, including diagnostics.
#[derive(Debug, Clone)]
pub struct ProfileOperationResult {
    pub requested: Option<InputProfile>,
    pub verified_profile: Option<InputProfile>,
    pub verification_succeeded: bool,
    pub message: String,
    pub detection: DiscordDetection,
    pub inspection: Option<AccessibilityInspection>,
    pub probe: Option<BackgroundProbeResult>,
    pub switch_attempt: Option<SwitchAttempt>,
    pub safety: Option<SafetyReport>,
}

/// Two-profile manager with concurrency lock, debounce, and verification gating.
pub struct ProfileManager {
    detection: DiscordDetectionService,
    automation: AutomationFacade,
    verification: VerificationMonitor,
    busy: Mutex<bool>,
    last_hotkey_at: Mutex<Option<Instant>>,
    verified_profile: Mutex<Option<InputProfile>>,
    logs: Mutex<Vec<DiagnosticLogEntry>>,
}

impl ProfileManager {
    pub fn new(
        detection: DiscordDetectionService,
        automation: AutomationFacade,
        verification: VerificationMonitor,
    ) -> Self {
        Self {
            detection,
            automation,
            verification,
            busy: Mutex::new(false),
            last_hotkey_at: Mutex::new(None),
            verified_profile: Mutex::new(None),
            logs: Mutex::new(Vec::new()),
        }
    }

    pub fn detect(&self) -> DiscordDetection {
        self.detection.detect()
    }

    pub fn verified_profile(&self) -> Option<InputProfile> {
        *self.verified_profile.lock()
    }

    pub fn logs(&self) -> Vec<DiagnosticLogEntry> {
        self.logs.lock().clone()
    }

    pub fn inspect_accessibility(&self) -> ProfileResult<ProfileOperationResult> {
        self.run_exclusive("inspect-accessibility", None, None, |this| {
            let detection = this.detection.detect();
            if !detection.detected {
                let result = ProfileOperationResult {
                    requested: None,
                    verified_profile: None,
                    verification_succeeded: false,
                    message: "Discord is not running.".into(),
                    detection,
                    inspection: None,
                    probe: None,
                    switch_attempt: None,
                    safety: None,
                };
                this.record("inspect-accessibility", None, None, &result, None);
                return Ok(result);
            }
            let before = this.verification.capture(&detection);
            match this.automation.inspect(&detection) {
                Ok(inspection) => {
                    let safety = this.verification.compare(before, &detection);
                    if safety.aborted {
                        this.clear_verified();
                        let result = aborted_result(detection, Some(inspection), None, safety);
                        this.record(
                            "inspect-accessibility",
                            None,
                            None,
                            &result,
                            Some("Focus changed during accessibility inspection.".into()),
                        );
                        return Err(ProfileError::Service(DiscordServiceError::FocusChanged));
                    }
                    if inspection.current_profile.is_some() && inspection.selection_state_readable {
                        *this.verified_profile.lock() = inspection.current_profile;
                    }
                    let result = ProfileOperationResult {
                        requested: None,
                        verified_profile: inspection.current_profile,
                        verification_succeeded: inspection.current_profile.is_some(),
                        message: if inspection.current_profile.is_some() {
                            "Current Input Profile was read from accessibility selection state."
                                .into()
                        } else {
                            "Accessibility inspection completed. Current Input Profile is unverified."
                                .into()
                        },
                        detection,
                        inspection: Some(inspection),
                        probe: None,
                        switch_attempt: None,
                        safety: Some(safety),
                    };
                    this.record("inspect-accessibility", None, None, &result, None);
                    Ok(result)
                }
                Err(err) => {
                    let safety = this.verification.compare(before, &detection);
                    this.record_error("inspect-accessibility", None, None, &detection, Some(safety), &err);
                    Err(err.into())
                }
            }
        })
    }

    pub fn test_background_interaction(&self) -> ProfileResult<ProfileOperationResult> {
        self.run_exclusive("background-probe", None, None, |this| {
            let detection = this.detection.detect();
            if !detection.detected {
                let result = ProfileOperationResult {
                    requested: None,
                    verified_profile: None,
                    verification_succeeded: false,
                    message: "Discord is not running.".into(),
                    detection,
                    inspection: None,
                    probe: None,
                    switch_attempt: None,
                    safety: None,
                };
                this.record("background-probe", None, None, &result, None);
                return Ok(result);
            }
            let before = this.verification.capture(&detection);
            match this.automation.probe_background(&detection) {
                Ok(probe) => {
                    let safety = this.verification.compare(before, &detection);
                    if safety.aborted || probe.safety.aborted {
                        this.clear_verified();
                        let result = aborted_result(detection, None, Some(probe), safety);
                        this.record(
                            "background-probe",
                            None,
                            None,
                            &result,
                            Some("Focus changed during background accessibility probe.".into()),
                        );
                        return Err(ProfileError::Service(DiscordServiceError::FocusChanged));
                    }
                    let result = ProfileOperationResult {
                        requested: None,
                        verified_profile: this.verified_profile(),
                        verification_succeeded: false,
                        message:
                            "Background accessibility probe completed without changing settings."
                                .into(),
                        detection,
                        inspection: None,
                        probe: Some(probe),
                        switch_attempt: None,
                        safety: Some(safety),
                    };
                    this.record("background-probe", None, None, &result, None);
                    Ok(result)
                }
                Err(err) => {
                    let safety = this.verification.compare(before, &detection);
                    this.record_error(
                        "background-probe",
                        None,
                        None,
                        &detection,
                        Some(safety),
                        &err,
                    );
                    Err(err.into())
                }
            }
        })
    }

    pub fn switch_profile(
        &self,
        target: InputProfile,
        hotkey: Option<String>,
    ) -> ProfileResult<ProfileOperationResult> {
        if hotkey.is_some() && !self.accept_hotkey() {
            return Ok(ProfileOperationResult {
                requested: Some(target),
                verified_profile: self.verified_profile(),
                verification_succeeded: false,
                message: "Ignored repeated hotkey press.".into(),
                detection: self.detection.detect(),
                inspection: None,
                probe: None,
                switch_attempt: None,
                safety: None,
            });
        }

        self.run_exclusive("switch-profile", hotkey.clone(), Some(target), |this| {
            // 1-2. Hotkey / request already identified the target profile.
            // 3. Check that Discord is running.
            let detection = this.detection.detect();
            if !detection.detected {
                this.clear_verified();
                let result = ProfileOperationResult {
                    requested: Some(target),
                    verified_profile: None,
                    verification_succeeded: false,
                    message: "Discord is not running.".into(),
                    detection,
                    inspection: None,
                    probe: None,
                    switch_attempt: None,
                    safety: None,
                };
                this.record(
                    "switch-profile",
                    hotkey.clone(),
                    Some(target),
                    &result,
                    None,
                );
                return Ok(result);
            }

            // 4. Check that the selected automation backend is available.
            let status = this.automation.status();
            if !status.available {
                let result = ProfileOperationResult {
                    requested: Some(target),
                    verified_profile: None,
                    verification_succeeded: false,
                    message: format!("Automation backend '{}' is unavailable.", status.id),
                    detection,
                    inspection: None,
                    probe: None,
                    switch_attempt: None,
                    safety: None,
                };
                this.record(
                    "switch-profile",
                    hotkey.clone(),
                    Some(target),
                    &result,
                    None,
                );
                return Ok(result);
            }

            let before = this.verification.capture(&detection);

            // 5. Inspect the current profile if possible.
            let inspection = this.automation.inspect(&detection).ok();
            if let Ok(Some(current)) = this.automation.read_current_profile(&detection) {
                *this.verified_profile.lock() = Some(current);
            } else if let Some(current) = inspection.as_ref().and_then(|item| item.current_profile)
            {
                if inspection
                    .as_ref()
                    .is_some_and(|item| item.selection_state_readable)
                {
                    *this.verified_profile.lock() = Some(current);
                }
            }

            let safety_after_inspect = this.verification.compare(before.clone(), &detection);
            if safety_after_inspect.aborted {
                this.clear_verified();
                let result = aborted_result(detection, inspection, None, safety_after_inspect);
                this.record(
                    "switch-profile",
                    hotkey.clone(),
                    Some(target),
                    &result,
                    Some("Focus changed before the profile switch attempt.".into()),
                );
                return Err(ProfileError::Service(DiscordServiceError::FocusChanged));
            }

            // 6. Attempt the profile change. Stage 1 backends refuse to mutate.
            let attempt = this.automation.switch_profile(&detection, target)?;
            let safety = this.verification.compare(before, &detection);
            if safety.aborted {
                this.clear_verified();
                let result = aborted_result(detection, inspection, None, safety);
                this.record(
                    "switch-profile",
                    hotkey.clone(),
                    Some(target),
                    &result,
                    Some("Focus changed during the profile switch attempt.".into()),
                );
                return Err(ProfileError::Service(DiscordServiceError::FocusChanged));
            }

            // 7-9. Verify, update the indicator only after verification, report failure otherwise.
            let verified = attempt.verification_succeeded
                && attempt.verified_profile == Some(target)
                && attempt.command_sent;
            if verified {
                *this.verified_profile.lock() = Some(target);
            } else {
                // Keep a previously verified reading only if inspection just confirmed it.
                if inspection
                    .as_ref()
                    .and_then(|item| item.current_profile)
                    .is_none()
                {
                    this.clear_verified();
                }
            }

            let result = ProfileOperationResult {
                requested: Some(target),
                verified_profile: this.verified_profile(),
                verification_succeeded: verified,
                message: if verified {
                    format!(
                        "{} is verified as the active Input Profile.",
                        target.as_str()
                    )
                } else {
                    format!(
                        "Could not verify a switch to {}. {}",
                        target.as_str(),
                        attempt.message
                    )
                },
                detection,
                inspection,
                probe: None,
                switch_attempt: Some(attempt),
                safety: Some(safety),
            };
            this.record(
                "switch-profile",
                hotkey.clone(),
                Some(target),
                &result,
                None,
            );
            info!(
                requested = target.as_str(),
                verified, "discord profile switch pipeline finished"
            );
            Ok(result)
        })
    }

    pub fn probe_rpc(&self) -> discord_profiles_service::RpcProbeResult {
        let probe = probe_discord_rpc();
        let detection = self.detection.detect();
        let result = ProfileOperationResult {
            requested: None,
            verified_profile: self.verified_profile(),
            verification_succeeded: false,
            message: probe
                .error
                .clone()
                .unwrap_or_else(|| "Discord RPC probe completed.".into()),
            detection,
            inspection: None,
            probe: None,
            switch_attempt: None,
            safety: None,
        };
        self.record_rpc(&result, &probe);
        probe
    }

    fn accept_hotkey(&self) -> bool {
        let mut last = self.last_hotkey_at.lock();
        let now = Instant::now();
        if last.is_some_and(|previous| now.duration_since(previous) < DEBOUNCE) {
            return false;
        }
        *last = Some(now);
        true
    }

    fn run_exclusive<T>(
        &self,
        _operation: &str,
        _hotkey: Option<String>,
        _target: Option<InputProfile>,
        work: impl FnOnce(&Self) -> ProfileResult<T>,
    ) -> ProfileResult<T> {
        {
            let mut busy = self.busy.lock();
            if *busy {
                return Err(ProfileError::Message(
                    "A Discord profile operation is already running.".into(),
                ));
            }
            *busy = true;
        }
        let result = work(self);
        *self.busy.lock() = false;
        result
    }

    fn clear_verified(&self) {
        *self.verified_profile.lock() = None;
    }

    fn record(
        &self,
        operation: &str,
        hotkey: Option<String>,
        requested: Option<InputProfile>,
        result: &ProfileOperationResult,
        error: Option<String>,
    ) {
        let entry = DiagnosticLogEntry {
            timestamp: chrono::Utc::now().to_rfc3339(),
            operation: operation.into(),
            triggered_hotkey: hotkey,
            requested_profile: requested,
            backend: Some(self.automation.status().id),
            detection: Some(result.detection.clone()),
            accessibility: result.inspection.clone(),
            rpc_probe: None,
            actions: vec![result.message.clone()],
            safety: result.safety.clone(),
            verification_succeeded: Some(result.verification_succeeded),
            verified_profile: result.verified_profile,
            error,
        };
        self.push_log(entry);
    }

    fn record_rpc(
        &self,
        result: &ProfileOperationResult,
        probe: &discord_profiles_service::RpcProbeResult,
    ) {
        let entry = DiagnosticLogEntry {
            timestamp: chrono::Utc::now().to_rfc3339(),
            operation: "rpc-probe".into(),
            triggered_hotkey: None,
            requested_profile: None,
            backend: Some("discord-rpc".into()),
            detection: Some(result.detection.clone()),
            accessibility: None,
            rpc_probe: Some(probe.clone()),
            actions: probe.notes.clone(),
            safety: None,
            verification_succeeded: Some(false),
            verified_profile: None,
            error: probe.error.clone(),
        };
        self.push_log(entry);
    }

    fn record_error(
        &self,
        operation: &str,
        hotkey: Option<String>,
        requested: Option<InputProfile>,
        detection: &DiscordDetection,
        safety: Option<SafetyReport>,
        err: &DiscordServiceError,
    ) {
        warn!(error = %err, operation, "discord profile operation failed");
        let result = ProfileOperationResult {
            requested,
            verified_profile: self.verified_profile(),
            verification_succeeded: false,
            message: err.to_string(),
            detection: detection.clone(),
            inspection: None,
            probe: None,
            switch_attempt: None,
            safety,
        };
        self.record(operation, hotkey, requested, &result, Some(err.to_string()));
    }

    fn push_log(&self, entry: DiagnosticLogEntry) {
        let mut logs = self.logs.lock();
        logs.push(entry);
        if logs.len() > MAX_LOGS {
            let overflow = logs.len() - MAX_LOGS;
            logs.drain(0..overflow);
        }
    }
}

fn aborted_result(
    detection: DiscordDetection,
    inspection: Option<AccessibilityInspection>,
    probe: Option<BackgroundProbeResult>,
    safety: SafetyReport,
) -> ProfileOperationResult {
    ProfileOperationResult {
        requested: None,
        verified_profile: None,
        verification_succeeded: false,
        message: "Focus or the foreground window changed. Further automation was aborted.".into(),
        detection,
        inspection,
        probe,
        switch_attempt: None,
        safety: Some(safety),
    }
}
