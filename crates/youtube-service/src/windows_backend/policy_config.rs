//! Adapter around the undocumented `IAudioPolicyConfigFactory` WinRT interface.
//!
//! Windows Settings → App volume and device preferences stores a per-process
//! playback endpoint through `Windows.Media.Internal.AudioPolicyConfig`.
//! Microsoft changed the interface IID between Windows 10 and Windows 11, so
//! this module probes every known IID instead of trusting the OS build number.
//!
//! The vtable is:
//! - IUnknown (3) + IInspectable (3) + 19 unused methods = slot 25
//! - `SetPersistedDefaultAudioEndpoint` at slot 25
//! - `GetPersistedDefaultAudioEndpoint` at slot 26
//! - `ClearAllPersistedApplicationDefaultEndpoints` at slot 27

use windows::core::{IUnknown, Interface, GUID, HSTRING};
use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, eRender, ERole};
use windows::Win32::System::WinRT::RoGetActivationFactory;

use crate::device_id::{pack_render_endpoint, unpack_render_endpoint};
use crate::router::{RouterError, RouterResult};

use super::com::ComGuard;

const ACTIVATABLE_CLASS: &str = "Windows.Media.Internal.AudioPolicyConfig";

/// Windows 11 / 21H2+ (`IAudioPolicyConfigFactoryVariantFor21H2`).
pub const IID_AUDIO_POLICY_CONFIG_21H2: GUID =
    GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);
/// Windows 10 1803–21H1 downlevel interface.
pub const IID_AUDIO_POLICY_CONFIG_DOWNLEVEL: GUID =
    GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258);
/// Windows 10 1709-era interface reported by some builds.
pub const IID_AUDIO_POLICY_CONFIG_1709: GUID =
    GUID::from_u128(0x32aa8e18_6496_4e24_9f94_b800e7eccc45);

const KNOWN_IIDS: &[GUID] = &[
    IID_AUDIO_POLICY_CONFIG_21H2,
    IID_AUDIO_POLICY_CONFIG_DOWNLEVEL,
    IID_AUDIO_POLICY_CONFIG_1709,
];

const SET_PERSISTED_INDEX: usize = 25;
const GET_PERSISTED_INDEX: usize = 26;

type SetPersistedFn = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    u32,
    i32,
    ERole,
    *mut core::ffi::c_void,
) -> windows::core::HRESULT;
type GetPersistedFn = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    u32,
    i32,
    ERole,
    *mut HSTRING,
) -> windows::core::HRESULT;

/// Initialized factory plus the IID that successfully queried.
pub struct AudioPolicyConfigFactory {
    raw: *mut core::ffi::c_void,
    pub iid: GUID,
}

unsafe impl Send for AudioPolicyConfigFactory {}
unsafe impl Sync for AudioPolicyConfigFactory {}

impl AudioPolicyConfigFactory {
    pub fn new() -> RouterResult<Self> {
        let _com = ComGuard::new()?;
        activate_factory()
    }

    pub fn set_persisted_endpoint(&self, pid: u32, device_id: &str) -> RouterResult<()> {
        let packed = pack_render_endpoint(device_id);
        let hstring = HSTRING::from(packed);
        let raw_device = hstring_as_ptr(&hstring);
        let mut last_error = None;
        let mut any_ok = false;
        for role in [eMultimedia, eConsole, eCommunications] {
            match self.set_role(pid, role, raw_device) {
                Ok(()) => any_ok = true,
                Err(err) => last_error = Some(err),
            }
        }
        if any_ok {
            Ok(())
        } else {
            Err(last_error.unwrap_or_else(|| {
                RouterError::Backend(
                    "SetPersistedDefaultAudioEndpoint failed for every role".into(),
                )
            }))
        }
    }

    pub fn get_persisted_endpoint(&self, pid: u32) -> RouterResult<Option<String>> {
        let _com = ComGuard::new()?;
        for role in [eMultimedia, eConsole] {
            match self.get_role(pid, role) {
                Ok(Some(device)) => return Ok(Some(device)),
                Ok(None) => {}
                Err(err) => {
                    tracing::debug!(pid, error = %err, "GetPersistedDefaultAudioEndpoint failed");
                }
            }
        }
        Ok(None)
    }

    pub fn clear_persisted_endpoint(&self, pid: u32) -> RouterResult<()> {
        let mut last_error = None;
        let mut any_ok = false;
        for role in [eMultimedia, eConsole, eCommunications] {
            match self.set_role(pid, role, std::ptr::null_mut()) {
                Ok(()) => any_ok = true,
                Err(err) => last_error = Some(err),
            }
        }
        if any_ok {
            Ok(())
        } else {
            Err(last_error.unwrap_or_else(|| {
                RouterError::Backend(
                    "clearing the persisted audio endpoint failed for every role".into(),
                )
            }))
        }
    }

    fn set_role(&self, pid: u32, role: ERole, device: *mut core::ffi::c_void) -> RouterResult<()> {
        let _com = ComGuard::new()?;
        let set = unsafe { vtable_method::<SetPersistedFn>(self.raw, SET_PERSISTED_INDEX) };
        let hr = unsafe { set(self.raw, pid, eRender.0, role, device) };
        if hr.is_ok() {
            Ok(())
        } else {
            Err(RouterError::Backend(format!(
                "SetPersistedDefaultAudioEndpoint(pid={pid}, role={role:?}) failed: {hr:?}"
            )))
        }
    }

    fn get_role(&self, pid: u32, role: ERole) -> RouterResult<Option<String>> {
        let get = unsafe { vtable_method::<GetPersistedFn>(self.raw, GET_PERSISTED_INDEX) };
        let mut device = HSTRING::new();
        let hr = unsafe { get(self.raw, pid, eRender.0, role, &mut device) };
        if hr.is_err() {
            return Err(RouterError::Backend(format!(
                "GetPersistedDefaultAudioEndpoint(pid={pid}, role={role:?}) failed: {hr:?}"
            )));
        }
        let rendered = device.to_string();
        Ok(unpack_render_endpoint(&rendered))
    }
}

impl Drop for AudioPolicyConfigFactory {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { drop(IUnknown::from_raw(self.raw)) };
            self.raw = std::ptr::null_mut();
        }
    }
}

/// Probe `IAudioPolicyConfigFactory` and return the IID that activated.
pub fn probe_factory_iid() -> RouterResult<GUID> {
    let factory = AudioPolicyConfigFactory::new()?;
    Ok(factory.iid)
}

fn activate_factory() -> RouterResult<AudioPolicyConfigFactory> {
    let class = HSTRING::from(ACTIVATABLE_CLASS);
    let inspectable: IUnknown = unsafe { RoGetActivationFactory(&class) }.map_err(|err| {
        RouterError::Backend(format!(
            "RoGetActivationFactory({ACTIVATABLE_CLASS}) failed: {err}"
        ))
    })?;

    if let Some(iid) = iid_from_inspectable(&inspectable) {
        if let Ok(factory) = query_factory(&inspectable, iid) {
            return Ok(factory);
        }
    }

    let mut last_error = None;
    for iid in KNOWN_IIDS {
        match query_factory(&inspectable, *iid) {
            Ok(factory) => return Ok(factory),
            Err(err) => last_error = Some(err),
        }
    }

    Err(last_error.unwrap_or_else(|| {
        RouterError::Backend("IAudioPolicyConfigFactory was not available for any known IID".into())
    }))
}

fn query_factory(inspectable: &IUnknown, iid: GUID) -> RouterResult<AudioPolicyConfigFactory> {
    let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
    unsafe { inspectable.query(&iid, &mut raw) }
        .ok()
        .map_err(|err| {
            RouterError::Backend(format!(
                "QueryInterface for IAudioPolicyConfigFactory {iid:?} failed: {err}"
            ))
        })?;
    if raw.is_null() {
        return Err(RouterError::Backend(
            "IAudioPolicyConfigFactory query returned a null interface".into(),
        ));
    }
    tracing::info!(iid = ?iid, "activated IAudioPolicyConfigFactory");
    Ok(AudioPolicyConfigFactory { raw, iid })
}

fn iid_from_inspectable(inspectable: &IUnknown) -> Option<GUID> {
    // IInspectable::GetIids is vtable slot 3. SoundSwitch uses the last IID.
    type GetIidsFn = unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut u32,
        *mut *mut GUID,
    ) -> windows::core::HRESULT;

    let raw = inspectable.as_raw();
    let get_iids = unsafe { vtable_method::<GetIidsFn>(raw, 3) };
    let mut count = 0u32;
    let mut iids: *mut GUID = std::ptr::null_mut();
    let hr = unsafe { get_iids(raw, &mut count, &mut iids) };
    if hr.is_err() || count == 0 || iids.is_null() {
        return None;
    }
    let last = unsafe { *iids.add((count - 1) as usize) };
    unsafe {
        windows::Win32::System::Com::CoTaskMemFree(Some(iids as *const _));
    }
    if KNOWN_IIDS.contains(&last) {
        Some(last)
    } else {
        tracing::warn!(iid = ?last, "AudioPolicyConfig factory reported an unknown IID");
        Some(last)
    }
}

fn hstring_as_ptr(value: &HSTRING) -> *mut core::ffi::c_void {
    unsafe { std::mem::transmute_copy(value) }
}

unsafe fn vtable_method<T>(raw: *mut core::ffi::c_void, index: usize) -> T {
    let vtable = *(raw as *const *const usize);
    std::mem::transmute_copy(&*vtable.add(index))
}
