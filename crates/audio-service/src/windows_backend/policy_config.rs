//! Adapter around the undocumented `IPolicyConfig` COM interface.
//!
//! Windows does not publish a supported API for changing the default playback
//! device. Every desktop audio switcher, including the Sound control panel,
//! uses `IPolicyConfig::SetDefaultEndpoint`. This module isolates that call so
//! the rest of the crate never touches the raw vtable.
//!
//! Windows 7 and later expose `IPolicyConfig` (`SetDefaultEndpoint` at slot 13).
//! Vista exposes `IPolicyConfigVista` (`SetDefaultEndpoint` at slot 12) because
//! that interface has no `ResetDeviceFormat` method. CLSID and IID must be
//! paired; mixing them returns `E_NOINTERFACE`.
//!
//! `IAudioEndpointVolume` only changes volume/mute on an already selected
//! endpoint and is intentionally not used here.

use windows::core::{IUnknown, Interface, GUID, PCWSTR};
use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, ERole};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::types::{AudioError, AudioResult};

use super::com::ComGuard;

/// CLSID_PolicyConfigClient (Windows 7+).
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
/// CLSID_PolicyConfigVistaClient.
const CLSID_POLICY_CONFIG_VISTA_CLIENT: GUID =
    GUID::from_u128(0x294935ce_f637_4e7c_a41b_ab255460b862);

/// IID_IPolicyConfig on Windows 7 and later.
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
/// IID_IPolicyConfigVista.
const IID_IPOLICY_CONFIG_VISTA: GUID = GUID::from_u128(0x568b9108_44bf_40b4_9006_86afe5b5a620);

/// `IPolicyConfig::SetDefaultEndpoint` is the 11th method after `IUnknown`.
const SET_DEFAULT_ENDPOINT_INDEX: usize = 13;
/// `IPolicyConfigVista::SetDefaultEndpoint` sits one slot earlier.
const SET_DEFAULT_ENDPOINT_VISTA_INDEX: usize = 12;

type SetDefaultEndpointFn =
    unsafe extern "system" fn(*mut core::ffi::c_void, PCWSTR, ERole) -> windows::core::HRESULT;

struct PolicyConfigClient {
    raw: *mut core::ffi::c_void,
    set_default_index: usize,
    label: &'static str,
}

impl Drop for PolicyConfigClient {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { drop(IUnknown::from_raw(self.raw)) };
            self.raw = std::ptr::null_mut();
        }
    }
}

/// Set `device_id` as the default playback endpoint for console, multimedia,
/// and communications roles so apps do not keep using a stale communications
/// default after a switch.
pub fn set_default_endpoint(device_id: &str) -> AudioResult<()> {
    let _com = ComGuard::new()?;
    let client = activate_policy_config()?;

    let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    let pcwstr = PCWSTR(wide.as_ptr());
    let set_default = unsafe { vtable_method(client.raw, client.set_default_index) };

    for role in [eConsole, eMultimedia, eCommunications] {
        let hr = unsafe { set_default(client.raw, pcwstr, role) };
        if hr.is_err() {
            return Err(AudioError::Backend(format!(
                "{}::SetDefaultEndpoint failed for role {role:?} on '{device_id}': {hr:?}. The device may have been unplugged.",
                client.label
            )));
        }
    }

    Ok(())
}

fn activate_policy_config() -> AudioResult<PolicyConfigClient> {
    match create_client(
        &CLSID_POLICY_CONFIG_CLIENT,
        &IID_IPOLICY_CONFIG,
        SET_DEFAULT_ENDPOINT_INDEX,
        "IPolicyConfig",
    ) {
        Ok(client) => Ok(client),
        Err(primary) => {
            tracing::warn!(
                error = %primary,
                "IPolicyConfig activation failed; trying IPolicyConfigVista"
            );
            create_client(
                &CLSID_POLICY_CONFIG_VISTA_CLIENT,
                &IID_IPOLICY_CONFIG_VISTA,
                SET_DEFAULT_ENDPOINT_VISTA_INDEX,
                "IPolicyConfigVista",
            )
            .map_err(|fallback| {
                AudioError::Backend(format!(
                    "failed to activate a PolicyConfig client ({primary}; vista fallback: {fallback})"
                ))
            })
        }
    }
}

fn create_client(
    clsid: &GUID,
    iid: &GUID,
    set_default_index: usize,
    label: &'static str,
) -> AudioResult<PolicyConfigClient> {
    let unknown: IUnknown = unsafe { CoCreateInstance(clsid, None, CLSCTX_ALL) }
        .map_err(|err| AudioError::Backend(format!("failed to create {label} client: {err}")))?;

    let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
    unsafe { unknown.query(iid, &mut raw) }
        .ok()
        .map_err(|err| AudioError::Backend(format!("{label} QueryInterface failed: {err}")))?;
    if raw.is_null() {
        return Err(AudioError::Backend(format!(
            "{label} query returned a null interface"
        )));
    }

    Ok(PolicyConfigClient {
        raw,
        set_default_index,
        label,
    })
}

unsafe fn vtable_method(raw: *mut core::ffi::c_void, index: usize) -> SetDefaultEndpointFn {
    let vtable = *(raw as *const *const usize);
    std::mem::transmute(*vtable.add(index))
}
