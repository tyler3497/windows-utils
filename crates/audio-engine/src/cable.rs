//! Virtual audio cable detection by friendly name and hardware ID.
//!
//! Known cables are identified so Audio Studio can render the mixer into the
//! cable's playback endpoint. Discord and games then select the matching
//! capture endpoint. Detection never changes Windows default devices.

use serde::{Deserialize, Serialize};

use crate::types::{CaptureDevice, DeviceFlow};

/// Official VB-Audio Virtual Cable download page. The driver is not bundled.
pub const VB_CABLE_DOWNLOAD_URL: &str = "https://vb-audio.com/Cable/";
/// Official VoiceMeeter download page.
pub const VOICEMEETER_DOWNLOAD_URL: &str = "https://vb-audio.com/Voicemeeter/";
/// Official Virtual Audio Cable (Eugene Muzychenko) download page.
pub const VAC_DOWNLOAD_URL: &str = "https://vac.muzychenko.net/en/";

/// Known virtual-cable families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CableKind {
    VbCable,
    VbCableA,
    VbCableB,
    VbCableC,
    VbCableD,
    VoiceMeeter,
    VoiceMeeterAux,
    VoiceMeeterVaio3,
    HiFiCable,
    Vac,
}

impl CableKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VbCable => "vbCable",
            Self::VbCableA => "vbCableA",
            Self::VbCableB => "vbCableB",
            Self::VbCableC => "vbCableC",
            Self::VbCableD => "vbCableD",
            Self::VoiceMeeter => "voiceMeeter",
            Self::VoiceMeeterAux => "voiceMeeterAux",
            Self::VoiceMeeterVaio3 => "voiceMeeterVaio3",
            Self::HiFiCable => "hiFiCable",
            Self::Vac => "vac",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::VbCable => "VB-Audio Virtual Cable",
            Self::VbCableA => "VB-Audio Cable A",
            Self::VbCableB => "VB-Audio Cable B",
            Self::VbCableC => "VB-Audio Cable C",
            Self::VbCableD => "VB-Audio Cable D",
            Self::VoiceMeeter => "VoiceMeeter Input",
            Self::VoiceMeeterAux => "VoiceMeeter Aux Input",
            Self::VoiceMeeterVaio3 => "VoiceMeeter VAIO3 Input",
            Self::HiFiCable => "VB-Audio Hi-Fi Cable",
            Self::Vac => "Virtual Audio Cable",
        }
    }
}

/// Endpoint identity used for cable matching. Hardware IDs are optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointDescriptor {
    pub id: String,
    pub name: String,
    pub hardware_id: Option<String>,
    pub flow: DeviceFlow,
    pub is_default: bool,
}

impl EndpointDescriptor {
    pub fn from_device(device: &CaptureDevice, hardware_id: Option<String>) -> Self {
        Self {
            id: device.id.clone(),
            name: device.name.clone(),
            hardware_id,
            flow: device.flow,
            is_default: device.is_default,
        }
    }

    pub fn as_capture_device(&self) -> CaptureDevice {
        CaptureDevice {
            id: self.id.clone(),
            name: self.name.clone(),
            flow: self.flow,
            is_default: self.is_default,
            is_available: true,
        }
    }
}

/// A detected cable render endpoint plus the capture name Discord should use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualCableMatch {
    pub kind: CableKind,
    pub render_id: String,
    pub render_name: String,
    pub capture_id: Option<String>,
    pub capture_name: String,
    pub hardware_id: Option<String>,
}

/// Classify a render endpoint as a known virtual cable.
pub fn classify_cable_render(name: &str, hardware_id: Option<&str>) -> Option<CableKind> {
    let name_l = name.to_ascii_lowercase();
    let hw_l = hardware_id.unwrap_or("").to_ascii_lowercase();

    if looks_like_capture_side(&name_l) {
        return None;
    }

    if name_l.contains("cable-a input") || name_l.contains("cable a input") {
        return Some(CableKind::VbCableA);
    }
    if name_l.contains("cable-b input") || name_l.contains("cable b input") {
        return Some(CableKind::VbCableB);
    }
    if name_l.contains("cable-c input") || name_l.contains("cable c input") {
        return Some(CableKind::VbCableC);
    }
    if name_l.contains("cable-d input") || name_l.contains("cable d input") {
        return Some(CableKind::VbCableD);
    }
    if name_l.contains("hi-fi cable input")
        || name_l.contains("hifi cable input")
        || name_l.contains("hi fi cable input")
    {
        return Some(CableKind::HiFiCable);
    }
    if name_l.contains("voicemeeter vaio3 input")
        || name_l.contains("voicemeeter vaio 3 input")
        || name_l.contains("voicemeeter vaio3")
    {
        return Some(CableKind::VoiceMeeterVaio3);
    }
    if name_l.contains("voicemeeter aux input") {
        return Some(CableKind::VoiceMeeterAux);
    }
    if name_l.contains("voicemeeter input") {
        return Some(CableKind::VoiceMeeter);
    }
    if name_l.contains("cable input") {
        return Some(CableKind::VbCable);
    }
    if is_vac_line_name(&name_l)
        && (name_l.contains("virtual audio cable")
            || name_l.contains("virtual")
            || hw_matches_vac(&hw_l)
            || name_l.starts_with("line "))
    {
        return Some(CableKind::Vac);
    }

    if hw_matches_hifi(&hw_l) {
        return Some(CableKind::HiFiCable);
    }
    if hw_matches_voicemeeter(&hw_l) {
        if name_l.contains("aux") {
            return Some(CableKind::VoiceMeeterAux);
        }
        if name_l.contains("vaio3") || name_l.contains("vaio 3") {
            return Some(CableKind::VoiceMeeterVaio3);
        }
        return Some(CableKind::VoiceMeeter);
    }
    if hw_matches_vb_cable(&hw_l) {
        if name_l.contains("cable-a") || name_l.contains("cable a") {
            return Some(CableKind::VbCableA);
        }
        if name_l.contains("cable-b") || name_l.contains("cable b") {
            return Some(CableKind::VbCableB);
        }
        return Some(CableKind::VbCable);
    }
    if hw_matches_vac(&hw_l) {
        return Some(CableKind::Vac);
    }
    None
}

/// Capture-side friendly name Discord, OBS, and games should select.
pub fn capture_side_name(kind: CableKind, render_name: &str) -> String {
    let replaced = replace_input_with_output(render_name);
    if replaced != render_name {
        return replaced;
    }
    match kind {
        CableKind::VbCable => "CABLE Output (VB-Audio Virtual Cable)".into(),
        CableKind::VbCableA => "CABLE-A Output (VB-Audio Cable A)".into(),
        CableKind::VbCableB => "CABLE-B Output (VB-Audio Cable B)".into(),
        CableKind::VbCableC => "CABLE-C Output (VB-Audio Cable C)".into(),
        CableKind::VbCableD => "CABLE-D Output (VB-Audio Cable D)".into(),
        CableKind::VoiceMeeter => "VoiceMeeter Output (VB-Audio VoiceMeeter VAIO)".into(),
        CableKind::VoiceMeeterAux => {
            "VoiceMeeter Aux Output (VB-Audio VoiceMeeter AUX VAIO)".into()
        }
        CableKind::VoiceMeeterVaio3 => "VoiceMeeter VAIO3 Output".into(),
        CableKind::HiFiCable => "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)".into(),
        CableKind::Vac => render_name.to_string(),
    }
}

/// Detect known virtual cables from enumerated render and capture endpoints.
pub fn detect_virtual_cables(
    render: &[EndpointDescriptor],
    capture: &[EndpointDescriptor],
) -> Vec<VirtualCableMatch> {
    let mut matches = Vec::new();
    for endpoint in render {
        if endpoint.flow != DeviceFlow::Render {
            continue;
        }
        let Some(kind) = classify_cable_render(&endpoint.name, endpoint.hardware_id.as_deref())
        else {
            continue;
        };
        let derived = capture_side_name(kind, &endpoint.name);
        let paired = pair_capture_endpoint(kind, &endpoint.name, &derived, capture);
        matches.push(VirtualCableMatch {
            kind,
            render_id: endpoint.id.clone(),
            render_name: endpoint.name.clone(),
            capture_id: paired.as_ref().map(|device| device.id.clone()),
            capture_name: paired
                .as_ref()
                .map(|device| device.name.clone())
                .unwrap_or(derived),
            hardware_id: endpoint.hardware_id.clone(),
        });
    }
    matches
}

/// Hint for a manually chosen render endpoint that is not a known cable.
pub fn manual_capture_hint(render_name: &str, capture: &[EndpointDescriptor]) -> String {
    let derived = replace_input_with_output(render_name);
    if let Some(found) = capture.iter().find(|device| {
        device.flow == DeviceFlow::Capture && names_loosely_match(&device.name, &derived)
    }) {
        return found.name.clone();
    }
    if derived != render_name {
        return derived;
    }
    render_name.to_string()
}

fn pair_capture_endpoint(
    kind: CableKind,
    render_name: &str,
    derived: &str,
    capture: &[EndpointDescriptor],
) -> Option<EndpointDescriptor> {
    capture
        .iter()
        .find(|device| {
            device.flow == DeviceFlow::Capture && names_loosely_match(&device.name, derived)
        })
        .cloned()
        .or_else(|| {
            capture
                .iter()
                .find(|device| {
                    device.flow == DeviceFlow::Capture
                        && classify_cable_capture(&device.name, device.hardware_id.as_deref())
                            == Some(kind)
                        && cable_stems_match(render_name, &device.name)
                })
                .cloned()
        })
}

fn classify_cable_capture(name: &str, hardware_id: Option<&str>) -> Option<CableKind> {
    let swapped = replace_output_with_input(name);
    classify_cable_render(&swapped, hardware_id).or_else(|| {
        if is_vac_line_name(&name.to_ascii_lowercase()) {
            classify_cable_render(name, hardware_id)
        } else {
            None
        }
    })
}

fn looks_like_capture_side(name_l: &str) -> bool {
    (name_l.contains("cable") && name_l.contains("output") && !name_l.contains("input"))
        || (name_l.contains("voicemeeter")
            && name_l.contains("output")
            && !name_l.contains("input"))
}

fn is_vac_line_name(name_l: &str) -> bool {
    let trimmed = name_l.trim();
    if let Some(rest) = trimmed.strip_prefix("line ") {
        let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        return !digits.is_empty();
    }
    false
}

fn hw_matches_vb_cable(hw: &str) -> bool {
    hw.contains("vbcable")
        || hw.contains("vbaudiovac")
        || hw.contains("vb-audio virtual cable")
        || hw.contains("vbaudio_cable")
        || (hw.contains("vb-audio") && hw.contains("cable") && !hw.contains("voicemeeter"))
        || (hw.contains("vbaudio") && hw.contains("cable") && !hw.contains("voicemeeter"))
}

fn hw_matches_voicemeeter(hw: &str) -> bool {
    hw.contains("voicemeeter")
}

fn hw_matches_hifi(hw: &str) -> bool {
    hw.contains("hifi cable") || hw.contains("hi-fi cable") || hw.contains("vbhifi")
}

fn hw_matches_vac(hw: &str) -> bool {
    hw.contains("virtual audio cable")
        || hw.contains("virtualaudiocable")
        || hw.contains("eu.muzychenko")
        || hw
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|part| part == "vac")
}

fn replace_input_with_output(name: &str) -> String {
    replace_token_ignore_case(name, "Input", "Output")
}

fn replace_output_with_input(name: &str) -> String {
    replace_token_ignore_case(name, "Output", "Input")
}

fn replace_token_ignore_case(name: &str, from: &str, to: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let needle = from.to_ascii_lowercase();
    if let Some(index) = lower.find(&needle) {
        let mut out = String::with_capacity(name.len() + to.len());
        out.push_str(&name[..index]);
        out.push_str(to);
        out.push_str(&name[index + from.len()..]);
        out
    } else {
        name.to_string()
    }
}

fn names_loosely_match(left: &str, right: &str) -> bool {
    let a = normalize_name(left);
    let b = normalize_name(right);
    a == b || a.contains(&b) || b.contains(&a)
}

fn cable_stems_match(render_name: &str, capture_name: &str) -> bool {
    let render = normalize_name(&replace_input_with_output(render_name));
    let capture = normalize_name(capture_name);
    render == capture || render.contains(&capture) || capture.contains(&render)
}

fn normalize_name(name: &str) -> String {
    name.to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, name: &str, flow: DeviceFlow, hw: Option<&str>) -> EndpointDescriptor {
        EndpointDescriptor {
            id: id.into(),
            name: name.into(),
            hardware_id: hw.map(str::to_string),
            flow,
            is_default: false,
        }
    }

    #[test]
    fn matches_vb_cable_input_and_ignores_output() {
        assert_eq!(
            classify_cable_render("CABLE Input (VB-Audio Virtual Cable)", None),
            Some(CableKind::VbCable)
        );
        assert_eq!(
            classify_cable_render("CABLE Output (VB-Audio Virtual Cable)", None),
            None
        );
        assert_eq!(
            classify_cable_render("CABLE-A Input (VB-Audio Cable A)", None),
            Some(CableKind::VbCableA)
        );
        assert_eq!(
            classify_cable_render("CABLE-B Input (VB-Audio Cable B)", None),
            Some(CableKind::VbCableB)
        );
    }

    #[test]
    fn matches_voicemeeter_hifi_and_vac() {
        assert_eq!(
            classify_cable_render("VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)", None),
            Some(CableKind::VoiceMeeter)
        );
        assert_eq!(
            classify_cable_render(
                "VoiceMeeter Aux Input (VB-Audio VoiceMeeter AUX VAIO)",
                None
            ),
            Some(CableKind::VoiceMeeterAux)
        );
        assert_eq!(
            classify_cable_render("Hi-Fi Cable Input (VB-Audio Hi-Fi Cable)", None),
            Some(CableKind::HiFiCable)
        );
        assert_eq!(
            classify_cable_render("Line 1 (Virtual Audio Cable)", None),
            Some(CableKind::Vac)
        );
        assert_eq!(classify_cable_render("Speakers (Realtek)", None), None);
    }

    #[test]
    fn matches_hardware_id_when_name_was_renamed() {
        assert_eq!(
            classify_cable_render("Game Mic Feed", Some("VBAudioVACWDM")),
            Some(CableKind::VbCable)
        );
        assert_eq!(
            classify_cable_render("Stream Bus", Some("VB-Audio VoiceMeeter")),
            Some(CableKind::VoiceMeeter)
        );
        assert_eq!(
            classify_cable_render("Line 2", Some("Virtual Audio Cable")),
            Some(CableKind::Vac)
        );
    }

    #[test]
    fn capture_side_name_swaps_input_to_output() {
        assert_eq!(
            capture_side_name(CableKind::VbCable, "CABLE Input (VB-Audio Virtual Cable)"),
            "CABLE Output (VB-Audio Virtual Cable)"
        );
        assert_eq!(
            capture_side_name(CableKind::Vac, "Line 1 (Virtual Audio Cable)"),
            "Line 1 (Virtual Audio Cable)"
        );
    }

    #[test]
    fn detect_pairs_render_and_capture_endpoints() {
        let render = vec![
            endpoint(
                "cable-in",
                "CABLE Input (VB-Audio Virtual Cable)",
                DeviceFlow::Render,
                Some("VBAudioVACWDM"),
            ),
            endpoint("speakers", "Speakers", DeviceFlow::Render, None),
        ];
        let capture = vec![endpoint(
            "cable-out",
            "CABLE Output (VB-Audio Virtual Cable)",
            DeviceFlow::Capture,
            Some("VBAudioVACWDM"),
        )];
        let found = detect_virtual_cables(&render, &capture);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, CableKind::VbCable);
        assert_eq!(found[0].capture_id.as_deref(), Some("cable-out"));
        assert_eq!(
            found[0].capture_name,
            "CABLE Output (VB-Audio Virtual Cable)"
        );
    }

    #[test]
    fn no_cable_returns_empty() {
        let render = vec![endpoint("speakers", "Speakers", DeviceFlow::Render, None)];
        let capture = vec![endpoint("mic", "Microphone", DeviceFlow::Capture, None)];
        assert!(detect_virtual_cables(&render, &capture).is_empty());
    }
}
