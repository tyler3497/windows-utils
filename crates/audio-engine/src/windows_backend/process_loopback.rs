//! Application loopback via `ActivateAudioInterfaceAsync`.

use std::mem::size_of;
use std::sync::mpsc;
use std::time::Duration;

use windows::core::{implement, IUnknown, Interface, Ref, HRESULT};
use windows::Win32::Media::Audio::{
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioClient, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Variant::VT_BLOB;

use crate::error::{EngineError, EngineResult};

const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(8);

/// Activate a process-loopback `IAudioClient` for `pid` and its child tree.
pub fn activate_process_loopback(pid: u32) -> EngineResult<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let raw = BlobPropVariant {
        vt: VT_BLOB.0,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        cb_size: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
        pad: 0,
        blob_data: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast(),
    };
    let prop_ptr = (&raw as *const BlobPropVariant).cast::<PROPVARIANT>();

    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler { tx }.into();

    let operation = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(prop_ptr),
            &handler,
        )
    }
    .map_err(|err| map_activation_error(err, pid))?;

    let client = rx
        .recv_timeout(ACTIVATION_TIMEOUT)
        .map_err(|_| EngineError::backend("application loopback activation timed out"))??;
    drop(operation);
    Ok(client)
}

fn map_activation_error(err: windows::core::Error, pid: u32) -> EngineError {
    let code = err.code().0 as u32;
    // E_NOTIMPL / E_NOINTERFACE / AUDCLNT_E_* on older builds.
    if code == 0x80004001 || code == 0x80004002 || code == 0x80070032 {
        EngineError::ProcessLoopbackUnsupported
    } else {
        EngineError::backend(format!(
            "ActivateAudioInterfaceAsync failed for process {pid}: {err}"
        ))
    }
}

#[repr(C)]
struct BlobPropVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    cb_size: u32,
    pad: u32,
    blob_data: *mut u8,
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    tx: mpsc::Sender<EngineResult<IAudioClient>>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        operation: Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let result = match operation.as_ref() {
            Some(operation) => unsafe {
                let mut activate_hr = HRESULT(0);
                let mut unknown: Option<IUnknown> = None;
                match operation.GetActivateResult(&mut activate_hr, &mut unknown) {
                    Ok(()) if activate_hr.is_ok() => unknown
                        .ok_or_else(|| {
                            EngineError::backend("process loopback returned a null audio client")
                        })
                        .and_then(|unk| {
                            unk.cast::<IAudioClient>().map_err(|err| {
                                EngineError::backend(format!(
                                    "process loopback client cast failed: {err}"
                                ))
                            })
                        }),
                    Ok(()) => Err(map_hresult(activate_hr)),
                    Err(err) => Err(EngineError::backend(format!(
                        "GetActivateResult failed: {err}"
                    ))),
                }
            },
            None => Err(EngineError::backend(
                "process loopback activation completed without an operation",
            )),
        };
        let _ = self.tx.send(result);
        Ok(())
    }
}

fn map_hresult(hr: HRESULT) -> EngineError {
    let code = hr.0 as u32;
    if code == 0x80004001 || code == 0x80004002 || code == 0x80070032 {
        EngineError::ProcessLoopbackUnsupported
    } else {
        EngineError::backend(format!(
            "application loopback activation failed: HRESULT 0x{code:08X}"
        ))
    }
}
