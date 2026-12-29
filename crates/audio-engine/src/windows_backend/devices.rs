//! Enumerate active render and capture endpoints. Never changes defaults.

use windows::core::PWSTR;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, EDataFlow, IMMDevice, IMMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

use crate::devices::DeviceCatalog;
use crate::error::{EngineError, EngineResult};
use crate::types::{CaptureDevice, DeviceFlow};

use super::com::{create_enumerator, ComGuard};

pub struct WindowsDeviceCatalog;

impl WindowsDeviceCatalog {
    pub fn new() -> EngineResult<Self> {
        let _com = ComGuard::new()?;
        let _enumerator = create_enumerator()?;
        Ok(Self)
    }

    fn with_enumerator<T>(
        &self,
        f: impl FnOnce(&IMMDeviceEnumerator) -> EngineResult<T>,
    ) -> EngineResult<T> {
        let _com = ComGuard::new()?;
        let enumerator = create_enumerator()?;
        f(&enumerator)
    }
}

impl DeviceCatalog for WindowsDeviceCatalog {
    fn list_devices(&self, flow: DeviceFlow) -> EngineResult<Vec<CaptureDevice>> {
        self.with_enumerator(|enumerator| enumerate_devices(enumerator, flow))
    }

    fn default_device(&self, flow: DeviceFlow) -> EngineResult<Option<CaptureDevice>> {
        self.with_enumerator(|enumerator| {
            let data_flow = data_flow(flow);
            match unsafe { enumerator.GetDefaultAudioEndpoint(data_flow, eConsole) } {
                Ok(device) => Ok(Some(device_from_endpoint(&device, flow, true)?)),
                Err(err) if err.code().0 as u32 == 0x80070490 => Ok(None),
                Err(err) => Err(EngineError::backend(format!(
                    "GetDefaultAudioEndpoint failed: {err}"
                ))),
            }
        })
    }
}

pub fn data_flow(flow: DeviceFlow) -> EDataFlow {
    match flow {
        DeviceFlow::Render => eRender,
        DeviceFlow::Capture => eCapture,
    }
}

pub fn enumerate_devices(
    enumerator: &IMMDeviceEnumerator,
    flow: DeviceFlow,
) -> EngineResult<Vec<CaptureDevice>> {
    let data_flow = data_flow(flow);
    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(data_flow, eConsole) }
        .ok()
        .and_then(|device| endpoint_id(&device).ok());

    let collection = unsafe { enumerator.EnumAudioEndpoints(data_flow, DEVICE_STATE_ACTIVE) }
        .map_err(|err| EngineError::backend(format!("EnumAudioEndpoints failed: {err}")))?;
    let count = unsafe { collection.GetCount() }
        .map_err(|err| EngineError::backend(format!("GetCount failed: {err}")))?;

    let mut devices = Vec::with_capacity(count as usize);
    for index in 0..count {
        let endpoint = unsafe { collection.Item(index) }
            .map_err(|err| EngineError::backend(format!("Item({index}) failed: {err}")))?;
        let id = endpoint_id(&endpoint)?;
        let is_default = default_id.as_ref() == Some(&id);
        match device_from_endpoint(&endpoint, flow, is_default) {
            Ok(device) => devices.push(device),
            Err(err) => {
                tracing::warn!(error = %err, "skipping audio endpoint that could not be read")
            }
        }
    }
    Ok(devices)
}

pub fn device_from_id(
    enumerator: &IMMDeviceEnumerator,
    device_id: &str,
    flow: DeviceFlow,
) -> EngineResult<IMMDevice> {
    let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { enumerator.GetDevice(windows::core::PCWSTR(wide.as_ptr())) }.map_err(|err| {
        EngineError::SourceUnavailable(format!(
            "audio device '{device_id}' is not available ({flow:?}): {err}"
        ))
    })
}

fn device_from_endpoint(
    endpoint: &IMMDevice,
    flow: DeviceFlow,
    is_default: bool,
) -> EngineResult<CaptureDevice> {
    let id = endpoint_id(endpoint)?;
    let name = friendly_name(endpoint).unwrap_or_else(|_| id.clone());
    Ok(CaptureDevice {
        id,
        name,
        flow,
        is_default,
        is_available: true,
    })
}

pub fn endpoint_id(endpoint: &IMMDevice) -> EngineResult<String> {
    let raw = unsafe { endpoint.GetId() }
        .map_err(|err| EngineError::backend(format!("IMMDevice::GetId failed: {err}")))?;
    pwstr_to_string(raw)
}

fn friendly_name(endpoint: &IMMDevice) -> EngineResult<String> {
    let store: IPropertyStore = unsafe { endpoint.OpenPropertyStore(STGM_READ) }
        .map_err(|err| EngineError::backend(format!("OpenPropertyStore failed: {err}")))?;
    let value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }
        .map_err(|err| EngineError::backend(format!("PKEY_Device_FriendlyName failed: {err}")))?;
    let rendered = value.to_string();
    if rendered.trim().is_empty() {
        return Err(EngineError::backend("device friendly name was empty"));
    }
    Ok(rendered)
}

fn pwstr_to_string(value: PWSTR) -> EngineResult<String> {
    if value.is_null() {
        return Err(EngineError::backend("endpoint id was null"));
    }
    let text = unsafe { value.to_string() }
        .map_err(|err| EngineError::backend(format!("invalid UTF-16 endpoint id: {err}")))?;
    unsafe { CoTaskMemFree(Some(value.0 as *const _)) };
    Ok(text)
}
