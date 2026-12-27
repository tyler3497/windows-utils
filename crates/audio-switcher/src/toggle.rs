//! Pure toggle decision logic for Device A / Device B / fallback.

use crate::settings::AudioSwitcherSettings;

/// Why the switcher chose a target device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleReason {
    DeviceAToB,
    DeviceBToA,
    NeitherToA,
    NeitherToB,
}

/// Successful toggle plan before availability is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TogglePlan {
    pub target_id: String,
    pub reason: ToggleReason,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TogglePlanError {
    #[error("Device A is not configured. Choose Device A in Settings.")]
    MissingDeviceA,
    #[error("Device B is not configured. Choose Device B in Settings.")]
    MissingDeviceB,
    #[error("Device A is not available. Reconnect it or choose Device B.")]
    DeviceAUnavailable,
    #[error("Neither Device A nor Device B is configured. Choose both devices in Settings.")]
    MissingDevices,
}

/// Decide which device a toggle should activate.
///
/// 1. If Device A is the current default, switch to Device B.
/// 2. If Device B is the current default, switch to Device A.
/// 3. Otherwise switch to Device A, or Device B when A is unavailable.
pub fn plan_toggle(
    current_default_id: Option<&str>,
    settings: &AudioSwitcherSettings,
) -> Result<TogglePlan, TogglePlanError> {
    plan_toggle_with_availability(current_default_id, settings, true, true)
}

/// Same as [`plan_toggle`], but prefers Device B when Device A is unavailable
/// and neither preferred device is the current default.
pub fn plan_toggle_with_availability(
    current_default_id: Option<&str>,
    settings: &AudioSwitcherSettings,
    device_a_available: bool,
    device_b_available: bool,
) -> Result<TogglePlan, TogglePlanError> {
    let device_a = settings.device_a.as_deref().filter(|id| !id.is_empty());
    let device_b = settings.device_b.as_deref().filter(|id| !id.is_empty());

    if current_default_id.is_some() && current_default_id == device_a {
        let target = device_b.ok_or(TogglePlanError::MissingDeviceB)?;
        return Ok(TogglePlan {
            target_id: target.to_string(),
            reason: ToggleReason::DeviceAToB,
        });
    }

    if current_default_id.is_some() && current_default_id == device_b {
        let target = device_a.ok_or(TogglePlanError::MissingDeviceA)?;
        return Ok(TogglePlan {
            target_id: target.to_string(),
            reason: ToggleReason::DeviceBToA,
        });
    }

    if let Some(target) = device_a {
        if device_a_available {
            return Ok(TogglePlan {
                target_id: target.to_string(),
                reason: ToggleReason::NeitherToA,
            });
        }
        if let Some(target_b) = device_b {
            if device_b_available {
                return Ok(TogglePlan {
                    target_id: target_b.to_string(),
                    reason: ToggleReason::NeitherToB,
                });
            }
        }
        return Err(TogglePlanError::DeviceAUnavailable);
    }

    if let Some(target) = device_b {
        return Ok(TogglePlan {
            target_id: target.to_string(),
            reason: ToggleReason::NeitherToB,
        });
    }

    Err(TogglePlanError::MissingDevices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(a: Option<&str>, b: Option<&str>, fallback: Option<&str>) -> AudioSwitcherSettings {
        AudioSwitcherSettings {
            device_a: a.map(str::to_string),
            device_b: b.map(str::to_string),
            fallback_device: fallback.map(str::to_string),
            global_shortcut: "Ctrl+Alt+A".into(),
            shortcut_enabled: true,
        }
    }

    #[test]
    fn toggles_from_a_to_b() {
        let plan = plan_toggle(
            Some("speakers"),
            &settings(Some("speakers"), Some("headset"), Some("hdmi")),
        )
        .unwrap();
        assert_eq!(plan.target_id, "headset");
        assert_eq!(plan.reason, ToggleReason::DeviceAToB);
    }

    #[test]
    fn toggles_from_b_to_a() {
        let plan = plan_toggle(
            Some("headset"),
            &settings(Some("speakers"), Some("headset"), Some("hdmi")),
        )
        .unwrap();
        assert_eq!(plan.target_id, "speakers");
        assert_eq!(plan.reason, ToggleReason::DeviceBToA);
    }

    #[test]
    fn neither_active_uses_device_a() {
        let plan = plan_toggle(
            Some("hdmi"),
            &settings(Some("speakers"), Some("headset"), Some("hdmi")),
        )
        .unwrap();
        assert_eq!(plan.target_id, "speakers");
        assert_eq!(plan.reason, ToggleReason::NeitherToA);
    }

    #[test]
    fn neither_active_uses_device_b_when_a_is_unavailable() {
        let plan = plan_toggle_with_availability(
            Some("hdmi"),
            &settings(Some("speakers"), Some("headset"), Some("hdmi")),
            false,
            true,
        )
        .unwrap();
        assert_eq!(plan.target_id, "headset");
        assert_eq!(plan.reason, ToggleReason::NeitherToB);
    }

    #[test]
    fn missing_targets_are_errors() {
        assert_eq!(
            plan_toggle(
                Some("speakers"),
                &settings(Some("speakers"), None, Some("hdmi"))
            )
            .unwrap_err(),
            TogglePlanError::MissingDeviceB
        );
        assert_eq!(
            plan_toggle(Some("other"), &settings(None, None, None)).unwrap_err(),
            TogglePlanError::MissingDevices
        );
    }
}
