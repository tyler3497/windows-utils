//! Pack and unpack MMDevice endpoint ids for `IAudioPolicyConfigFactory`.
//!
//! `IMMDevice::GetId` returns `{0.0.0.00000000}.{guid}`. The per-app policy
//! API expects the SWD interface path used by Windows Settings.

const MMDEVAPI_PREFIX: &str = r"\\?\SWD#MMDEVAPI#";
const RENDER_INTERFACE: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";

/// Convert an `IMMDevice` id into the persisted-endpoint device path.
pub fn pack_render_endpoint(device_id: &str) -> String {
    let unpacked = unpack_render_endpoint(device_id).unwrap_or_else(|| device_id.to_string());
    format!("{MMDEVAPI_PREFIX}{unpacked}{RENDER_INTERFACE}")
}

/// Recover the `IMMDevice` id from a persisted-endpoint path.
pub fn unpack_render_endpoint(device_id: &str) -> Option<String> {
    let trimmed = device_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_prefix = trimmed.strip_prefix(MMDEVAPI_PREFIX).unwrap_or(trimmed);
    let without_suffix = without_prefix
        .strip_suffix(RENDER_INTERFACE)
        .unwrap_or(without_prefix);
    if without_suffix.is_empty() {
        None
    } else {
        Some(without_suffix.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_ids_round_trip() {
        let id = "{0.0.0.00000000}.{8b5c2b5e-2c2e-4d4e-9c1a-1f0e2d3c4b5a}";
        let packed = pack_render_endpoint(id);
        assert_eq!(
            packed,
            r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{8b5c2b5e-2c2e-4d4e-9c1a-1f0e2d3c4b5a}#{e6327cad-dcec-4949-ae8a-991e976a79d2}"
        );
        assert_eq!(unpack_render_endpoint(&packed).as_deref(), Some(id));
        assert_eq!(unpack_render_endpoint(id).as_deref(), Some(id));
        assert_eq!(unpack_render_endpoint(""), None);
    }
}
