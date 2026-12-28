//! Read-only Discord IPC / RPC probe.
//!
//! This module inspects documented local pipes and, when a pipe accepts a
//! connection, performs a handshake plus GET_VOICE_SETTINGS. It never calls
//! AUTHORIZE (that would show a Discord modal), never sends SET_VOICE_SETTINGS,
//! and never logs tokens.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::time::Duration;

use serde_json::{json, Value};

use crate::types::{RpcProbeResult, DOCUMENTED_VOICE_SETTINGS_FIELDS};

const PIPE_COUNT: u8 = 10;
const HANDSHAKE_CLIENT_ID: &str = "windows-utils-discord-profiles-probe";

pub fn discover_ipc_pipes() -> Vec<String> {
    let mut pipes = Vec::new();
    for index in 0..PIPE_COUNT {
        let path = format!(r"\\.\pipe\discord-ipc-{index}");
        if pipe_exists(&path) {
            pipes.push(path);
        }
    }
    pipes
}

fn pipe_exists(path: &str) -> bool {
    OpenOptions::new().read(true).write(true).open(path).is_ok()
}

/// Probe Discord's documented local RPC interface without changing settings.
pub fn probe_rpc() -> RpcProbeResult {
    let pipes_found = discover_ipc_pipes();
    let documented_fields = DOCUMENTED_VOICE_SETTINGS_FIELDS
        .iter()
        .map(|field| (*field).to_string())
        .collect::<Vec<_>>();
    let mut notes = vec![
        "Documented GET_VOICE_SETTINGS / SET_VOICE_SETTINGS fields do not include Input Profile, Voice Isolation, or Studio.".into(),
        "noise_suppression is a boolean Krisp/standard toggle and is not equivalent to Discord's Input Profile.".into(),
        "RPC commands require AUTHORIZE. This probe never opens the Discord authorization modal.".into(),
    ];

    if pipes_found.is_empty() {
        return RpcProbeResult {
            pipes_found,
            connected_pipe: None,
            handshake_ok: false,
            authenticated: false,
            get_voice_settings_attempted: false,
            documented_fields,
            input_profile_field_present: false,
            error: Some("No Discord IPC pipes were found.".into()),
            notes,
        };
    }

    for pipe in &pipes_found {
        match probe_pipe(pipe) {
            Ok(mut result) => {
                result.pipes_found = pipes_found;
                result.documented_fields = documented_fields;
                result.notes.append(&mut notes);
                return result;
            }
            Err(err) => {
                notes.push(format!("Pipe {pipe} probe failed: {err}"));
            }
        }
    }

    RpcProbeResult {
        pipes_found,
        connected_pipe: None,
        handshake_ok: false,
        authenticated: false,
        get_voice_settings_attempted: false,
        documented_fields,
        input_profile_field_present: false,
        error: Some(
            "Discord IPC pipes were present but the documented handshake did not complete.".into(),
        ),
        notes,
    }
}

fn probe_pipe(path: &str) -> Result<RpcProbeResult, String> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|err| err.to_string())?;

    write_frame(
        &mut file,
        0,
        &json!({
            "v": 1,
            "client_id": HANDSHAKE_CLIENT_ID,
        }),
    )?;
    let handshake = read_frame(&mut file)?;
    let handshake_ok = handshake.get("evt").and_then(Value::as_str) == Some("READY")
        || handshake.get("cmd").and_then(Value::as_str) == Some("DISPATCH");

    let mut get_voice_settings_attempted = false;
    let mut authenticated = false;
    let mut error = None;
    let mut input_profile_field_present = false;
    let mut notes = Vec::new();

    if handshake_ok {
        get_voice_settings_attempted = true;
        write_frame(
            &mut file,
            1,
            &json!({
                "cmd": "GET_VOICE_SETTINGS",
                "nonce": "stage1-get-voice-settings",
                "args": {}
            }),
        )?;
        match read_frame(&mut file) {
            Ok(payload) => {
                if let Some(code) = payload.pointer("/data/code").and_then(Value::as_i64) {
                    error = Some(format!(
                        "GET_VOICE_SETTINGS returned Discord RPC error {code}. Authorization was not bypassed."
                    ));
                    notes.push(
                        "Unauthenticated RPC clients receive error 4006 until the user authorizes an approved app.".into(),
                    );
                } else if let Some(data) = payload.get("data") {
                    authenticated = true;
                    input_profile_field_present = data.get("input_profile").is_some()
                        || data.get("inputProfile").is_some()
                        || data.get("voice_isolation").is_some();
                    notes.push(
                        "GET_VOICE_SETTINGS succeeded. Inspected keys for an Input Profile field."
                            .into(),
                    );
                }
            }
            Err(err) => {
                error = Some(format!("GET_VOICE_SETTINGS read failed: {err}"));
            }
        }
    } else {
        error = Some("Discord IPC handshake did not return READY.".into());
        notes.push(format!(
            "Handshake response keys: {}",
            handshake
                .as_object()
                .map(|map| map.keys().cloned().collect::<Vec<_>>().join(", "))
                .unwrap_or_else(|| "non-object".into())
        ));
    }

    // Give Discord a brief moment; the pipe is closed when `file` drops.
    std::thread::sleep(Duration::from_millis(10));

    Ok(RpcProbeResult {
        pipes_found: Vec::new(),
        connected_pipe: Some(path.to_string()),
        handshake_ok,
        authenticated,
        get_voice_settings_attempted,
        documented_fields: Vec::new(),
        input_profile_field_present,
        error,
        notes,
    })
}

fn write_frame(file: &mut std::fs::File, opcode: u32, payload: &Value) -> Result<(), String> {
    let body = serde_json::to_vec(payload).map_err(|err| err.to_string())?;
    let mut header = [0u8; 8];
    header[..4].copy_from_slice(&opcode.to_le_bytes());
    header[4..].copy_from_slice(&(body.len() as u32).to_le_bytes());
    file.write_all(&header).map_err(|err| err.to_string())?;
    file.write_all(&body).map_err(|err| err.to_string())?;
    file.flush().map_err(|err| err.to_string())?;
    Ok(())
}

fn read_frame(file: &mut std::fs::File) -> Result<Value, String> {
    let mut header = [0u8; 8];
    file.read_exact(&mut header)
        .map_err(|err| err.to_string())?;
    let length = u32::from_le_bytes(header[4..8].try_into().unwrap_or([0; 4])) as usize;
    if length > 1_000_000 {
        return Err("Discord IPC frame was unreasonably large".into());
    }
    let mut body = vec![0u8; length];
    file.read_exact(&mut body).map_err(|err| err.to_string())?;
    serde_json::from_slice(&body).map_err(|err| err.to_string())
}
