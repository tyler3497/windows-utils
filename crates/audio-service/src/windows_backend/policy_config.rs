//! Adapter around the undocumented `IPolicyConfig` COM interface.
//!
//! Windows does not publish a supported API for changing the default playback
//! device. Every desktop audio switcher, including the Sound control panel,
//! uses `IPolicyConfig::SetDefaultEndpoint`. This module isolates that call so
//! the rest of the crate never touches the raw vtable.
//!
//! `IAudioEndpointVolume` only changes volume/mute on an already selected
//! endpoint and is intentionally not used here.

use windows::core::{IUnknown, Interface, GUID, PCWSTR};
use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, ERole};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::types::{AudioError, AudioResult};

use super::com::ComGuard;

/// CLSID_PolicyConfigClient
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// IID_IPolicyConfig on Windows 7 and later.
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

/// `SetDefaultEndpoint` is the 11th method after `IUnknown` (vtable index 13).
const SET_DEFAULT_ENDPOINT_INDEX: usize = 13;

type SetDefaultEndpointFn =
    unsafe extern "system" fn(*mut core::ffi::c_void, PCWSTR, ERole) -> windows::core::HRESULT;

/// Set `device_id` as the default playback endpoint for console, multimedia,
/// and communications roles so apps do not keep using a stale communications
/// default after a switch.
pub fn set_default_endpoint(device_id: &str) -> AudioResult<()> {
    let _com = ComGuard::new()?;
    let unknown: IUnknown =
        unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }.map_err(
            |err| AudioError::Backend(format!("failed to create PolicyConfigClient: {err}")),
        )?;

    let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
    unsafe { unknown.query(&IID_IPOLICY_CONFIG, &mut raw) }
        .ok()
        .map_err(|err| {
            AudioError::Backend(format!(
                "PolicyConfigClient does not expose IPolicyConfig: {err}"
            ))
        })?;
    if raw.is_null() {
        return Err(AudioError::Backend(
            "IPolicyConfig query returned a null interface".into(),
        ));
    }

    let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    let pcwstr = PCWSTR(wide.as_ptr());
    let set_default = unsafe { vtable_method(raw) };

    let mut result = Ok(());
    for role in [eConsole, eMultimedia, eCommunications] {
        let hr = unsafe { set_default(raw, pcwstr, role) };
        if hr.is_err() {
            result = Err(AudioError::Backend(format!(
                "IPolicyConfig::SetDefaultEndpoint failed for role {role:?} on '{device_id}': {hr:?}. The device may have been unplugged."
            )));
            break;
        }
    }

    unsafe { drop(IUnknown::from_raw(raw)) };
    result
}

unsafe fn vtable_method(raw: *mut core::ffi::c_void) -> SetDefaultEndpointFn {
    let vtable = *(raw as *const *const usize);
    std::mem::transmute(*vtable.add(SET_DEFAULT_ENDPOINT_INDEX))
}
