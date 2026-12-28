//! Windows UI Automation inspection for Discord.
//!
//! Stage 1 is non-mutating: the backend may wake Chromium accessibility with
//! WM_GETOBJECT, walk the UIA tree, and read pattern availability. It never
//! calls Invoke, Select, Toggle, SetForegroundWindow, or SendInput.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationSelectionPattern, IUIAutomationTogglePattern,
    IUIAutomationTreeWalker, TreeScope_Element, UIA_InvokePatternId, UIA_SelectionItemPatternId,
    UIA_SelectionPatternId, UIA_TogglePatternId, UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_GETOBJECT,
};

use crate::automation::DiscordAutomationBackend;
use crate::error::{DiscordServiceError, DiscordServiceResult};
use crate::types::{
    AccessibilityInspection, BackendStatus, BackgroundProbeResult, DiscordDetection, InputProfile,
    SafetyReport, SupportLevel, SwitchAttempt, UiaElementInfo,
};
use crate::windows_backend::com::ComGuard;
use crate::windows_backend::verification::capture_foreground;

const MAX_ELEMENTS: usize = 400;
const MAX_DEPTH: u32 = 14;
const OBJID_CLIENT: i32 = -4;

/// Stage 1 UI Automation backend. Switching stays gated.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsUiaBackend;

impl DiscordAutomationBackend for WindowsUiaBackend {
    fn id(&self) -> &'static str {
        "windows-uia"
    }

    fn status(&self) -> BackendStatus {
        BackendStatus {
            id: self.id().into(),
            label: "Windows UI Automation".into(),
            available: true,
            switching_supported: false,
            verification_supported: false,
            support_level: SupportLevel::Experimental,
            notes: "Stage 1 inspects Discord's accessibility tree without changing settings. Input Profile switching stays disabled until a live signed-in client confirms a non-disruptive method.".into(),
        }
    }

    fn inspect_accessibility(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<AccessibilityInspection> {
        inspect_discord(detection, true)
    }

    fn probe_background_interaction(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<BackgroundProbeResult> {
        if !detection.detected {
            return Err(DiscordServiceError::DiscordNotRunning);
        }
        let before = capture_foreground(detection);
        let inspection = inspect_discord(detection, true)?;
        let mut elements_read = 0usize;
        let mut patterns_queried = 0usize;
        for element in &inspection.elements {
            elements_read += 1;
            if element.invoke_pattern {
                patterns_queried += 1;
            }
            if element.selection_item_pattern {
                patterns_queried += 1;
            }
            if element.toggle_pattern {
                patterns_queried += 1;
            }
        }
        let after_detection = detection.clone();
        let after = capture_foreground(&after_detection);
        let safety = SafetyReport::compare(before, after);
        if safety.aborted {
            return Err(DiscordServiceError::FocusChanged);
        }
        Ok(BackgroundProbeResult {
            attempted: true,
            mutated_settings: false,
            elements_read,
            patterns_queried,
            notes: vec![
                "Background probe read names and pattern availability only.".into(),
                "Invoke, Select, Toggle, mouse, and keyboard injection were not used.".into(),
            ],
            safety,
        })
    }

    fn read_current_profile(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<Option<InputProfile>> {
        let inspection = inspect_discord(detection, true)?;
        Ok(inspection.current_profile)
    }

    fn switch_profile(
        &self,
        detection: &DiscordDetection,
        target: InputProfile,
    ) -> DiscordServiceResult<SwitchAttempt> {
        if !detection.detected {
            return Err(DiscordServiceError::DiscordNotRunning);
        }
        let before = capture_foreground(detection);
        let inspection = inspect_discord(detection, true)?;
        let after = capture_foreground(detection);
        let safety = SafetyReport::compare(before, after);
        if safety.aborted {
            return Err(DiscordServiceError::FocusChanged);
        }

        let mut reasons: Vec<String> = Vec::new();
        if !inspection.voice_isolation_found || !inspection.studio_found {
            reasons.push(
                "Voice Isolation and Studio controls were not both discoverable in Discord's current accessibility tree.".into(),
            );
        }
        if !inspection.invoke_supported && !inspection.selection_item_supported {
            reasons.push(
                "Discovered controls did not expose Invoke or SelectionItem patterns that could be used without a live verification pass.".into(),
            );
        }
        reasons.push(
            "Stage 1 keeps switching disabled until a signed-in Discord client confirms that selecting Input Profile does not change the foreground window or keyboard focus.".into(),
        );

        Ok(SwitchAttempt {
            requested: target,
            command_sent: false,
            verified_profile: inspection.current_profile,
            verification_succeeded: false,
            message: reasons.join(" "),
            safety: Some(safety),
        })
    }
}

fn inspect_discord(
    detection: &DiscordDetection,
    wake_chromium: bool,
) -> DiscordServiceResult<AccessibilityInspection> {
    if !detection.detected {
        return Err(DiscordServiceError::DiscordNotRunning);
    }

    let before = capture_foreground(detection);
    let _com = ComGuard::new()?;
    let automation: IUIAutomation = unsafe {
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|err| {
            DiscordServiceError::Message(format!("UI Automation is unavailable: {err}"))
        })?
    };

    let mut notes = vec![
        "Chromium and Electron keep the renderer accessibility tree sparse until an assistive client queries it.".into(),
        "This inspection never activates, restores, or foregrounds Discord.".into(),
    ];
    let mut chromium_accessibility_wake_attempted = false;
    if wake_chromium {
        chromium_accessibility_wake_attempted = wake_chromium_accessibility(detection);
        if chromium_accessibility_wake_attempted {
            notes.push(
                "Sent WM_GETOBJECT to Chromium render widgets to request the accessibility tree without changing window activation.".into(),
            );
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    let walker = unsafe {
        automation.ControlViewWalker().map_err(|err| {
            DiscordServiceError::Message(format!("UI Automation tree walker failed: {err}"))
        })?
    };

    let mut elements = Vec::new();
    for window in &detection.windows {
        if elements.len() >= MAX_ELEMENTS {
            break;
        }
        let hwnd = HWND(window.hwnd as *mut core::ffi::c_void);
        match unsafe { automation.ElementFromHandle(hwnd) } {
            Ok(root) => walk_element(&walker, &root, 0, &mut elements),
            Err(err) => notes.push(format!(
                "ElementFromHandle failed for HWND {:#x}: {err}",
                window.hwnd
            )),
        }
    }

    let after = capture_foreground(detection);
    let safety = SafetyReport::compare(before, after);
    if safety.aborted {
        return Err(DiscordServiceError::FocusChanged);
    }

    let voice_isolation_found = elements
        .iter()
        .any(|element| contains_label(&element.name, "voice isolation"));
    let studio_found = elements
        .iter()
        .any(|element| is_studio_label(&element.name));
    let input_profile_found = elements
        .iter()
        .any(|element| contains_label(&element.name, "input profile"));
    let invoke_supported = elements.iter().any(|element| {
        element.invoke_pattern
            && (contains_label(&element.name, "voice isolation") || is_studio_label(&element.name))
    });
    let selection_item_supported = elements.iter().any(|element| {
        element.selection_item_pattern
            && (contains_label(&element.name, "voice isolation") || is_studio_label(&element.name))
    });
    let toggle_supported = elements.iter().any(|element| {
        element.toggle_pattern
            && (contains_label(&element.name, "voice isolation") || is_studio_label(&element.name))
    });
    let current_profile = verified_profile_from_elements(&elements);
    let selection_state_readable = current_profile.is_some();

    if detection.windows.is_empty() {
        notes.push(
            "Discord processes were found, but no top-level windows were enumerated. Discord may be running only in the tray.".into(),
        );
    }
    if !voice_isolation_found || !studio_found {
        notes.push(
            "Voice Isolation / Studio were not visible in the current tree. Discord typically exposes those controls only while User Settings → Voice & Video is open.".into(),
        );
    }
    if elements.len() <= detection.windows.len().saturating_mul(3) {
        notes.push(
            "The discovered tree is sparse. Chromium accessibility may still be disabled, or Discord may be minimized.".into(),
        );
    }

    Ok(AccessibilityInspection {
        backend: "windows-uia".into(),
        chromium_accessibility_wake_attempted,
        windows_inspected: detection.windows.len(),
        elements_discovered: elements.len(),
        voice_isolation_found,
        studio_found,
        input_profile_found,
        selection_state_readable,
        invoke_supported,
        selection_item_supported,
        toggle_supported,
        current_profile,
        notes,
        elements,
        safety: Some(safety),
    })
}

fn walk_element(
    walker: &IUIAutomationTreeWalker,
    element: &IUIAutomationElement,
    depth: u32,
    out: &mut Vec<UiaElementInfo>,
) {
    if out.len() >= MAX_ELEMENTS || depth > MAX_DEPTH {
        return;
    }
    if let Some(info) = describe_element(element, depth) {
        out.push(info);
    }
    if depth == MAX_DEPTH {
        return;
    }
    let mut child = unsafe { walker.GetFirstChildElement(element) }.ok();
    while let Some(current) = child {
        if out.len() >= MAX_ELEMENTS {
            break;
        }
        walk_element(walker, &current, depth + 1, out);
        child = unsafe { walker.GetNextSiblingElement(&current) }.ok();
    }
}

fn describe_element(element: &IUIAutomationElement, depth: u32) -> Option<UiaElementInfo> {
    let name = bstr_property(|| unsafe { element.CurrentName() });
    let automation_id = bstr_property(|| unsafe { element.CurrentAutomationId() });
    let class_name = bstr_property(|| unsafe { element.CurrentClassName() });
    let control_type = unsafe { element.CurrentControlType() }
        .map(control_type_name)
        .unwrap_or_else(|_| "unknown".into());
    let is_enabled = unsafe { element.CurrentIsEnabled() }
        .map(|value| value.as_bool())
        .unwrap_or(false);
    let is_offscreen = unsafe { element.CurrentIsOffscreen() }
        .map(|value| value.as_bool())
        .unwrap_or(false);

    let invoke_pattern = unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            .is_ok()
    };
    let selection_item = unsafe {
        element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
    };
    let selection_item_pattern = selection_item.is_ok();
    let is_selected = selection_item.ok().and_then(|pattern| {
        unsafe { pattern.CurrentIsSelected() }
            .ok()
            .map(|value| value.as_bool())
    });
    let toggle_pattern = unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .is_ok()
    };
    let selection_pattern = unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId)
            .is_ok()
    };

    if name.is_empty()
        && automation_id.is_empty()
        && class_name.is_empty()
        && !invoke_pattern
        && !selection_item_pattern
    {
        return None;
    }

    let _ = TreeScope_Element;
    Some(UiaElementInfo {
        name,
        automation_id,
        class_name,
        control_type,
        is_enabled,
        is_offscreen,
        invoke_pattern,
        selection_item_pattern,
        toggle_pattern,
        selection_pattern,
        is_selected,
        depth,
    })
}

fn verified_profile_from_elements(elements: &[UiaElementInfo]) -> Option<InputProfile> {
    let voice = elements.iter().find(|element| {
        contains_label(&element.name, "voice isolation") && element.is_selected == Some(true)
    });
    let studio = elements
        .iter()
        .find(|element| is_studio_label(&element.name) && element.is_selected == Some(true));
    match (voice.is_some(), studio.is_some()) {
        (true, false) => Some(InputProfile::VoiceIsolation),
        (false, true) => Some(InputProfile::Studio),
        _ => None,
    }
}

fn contains_label(name: &str, needle: &str) -> bool {
    name.to_ascii_lowercase().contains(needle)
}

fn is_studio_label(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    normalized == "studio" || normalized.starts_with("studio ")
}

fn bstr_property<F>(read: F) -> String
where
    F: FnOnce() -> windows::core::Result<windows::core::BSTR>,
{
    read()
        .ok()
        .map(|value| value.to_string())
        .unwrap_or_default()
}

fn control_type_name(control_type: UIA_CONTROLTYPE_ID) -> String {
    match control_type.0 {
        50000 => "Button".into(),
        50002 => "CheckBox".into(),
        50003 => "ComboBox".into(),
        50004 => "Edit".into(),
        50007 => "ListItem".into(),
        50008 => "List".into(),
        50013 => "RadioButton".into(),
        50019 => "TabItem".into(),
        50020 => "Tab".into(),
        50025 => "Custom".into(),
        50026 => "Group".into(),
        50030 => "Document".into(),
        50032 => "Window".into(),
        50033 => "Pane".into(),
        other => format!("ControlType({other})"),
    }
}

fn wake_chromium_accessibility(detection: &DiscordDetection) -> bool {
    let mut woke = false;
    for window in &detection.windows {
        let hwnd = HWND(window.hwnd as *mut core::ffi::c_void);
        if send_get_object(hwnd) {
            woke = true;
        }
        unsafe {
            let _ = EnumChildWindows(
                Some(hwnd),
                Some(enum_child_proc),
                LPARAM(&mut woke as *mut bool as isize),
            );
        }
    }
    woke
}

unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    let mut class_buffer = [0u16; 256];
    let len = GetClassNameW(hwnd, &mut class_buffer);
    if len > 0 {
        let class_name = String::from_utf16_lossy(&class_buffer[..len as usize]);
        if class_name.starts_with("Chrome_RenderWidgetHostHWND") && send_get_object(hwnd) {
            let woke = &mut *(lparam.0 as *mut bool);
            *woke = true;
        }
    }
    windows::core::BOOL(1)
}

fn send_get_object(hwnd: HWND) -> bool {
    let mut result = 0usize;
    let status = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETOBJECT,
            WPARAM(0),
            LPARAM(OBJID_CLIENT as isize),
            SMTO_ABORTIFHUNG,
            200,
            Some(&mut result),
        )
    };
    status.0 != 0
}
