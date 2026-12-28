use crate::error::{DiscordServiceError, DiscordServiceResult};
use crate::types::ParsedHotkey;

const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;
const MOD_NOREPEAT: u32 = 0x4000;

/// Parse UI strings such as `Ctrl+Alt+F9` into RegisterHotKey modifiers and a VK code.
pub fn parse_hotkey(input: &str) -> DiscordServiceResult<ParsedHotkey> {
    let parts: Vec<&str> = input
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(DiscordServiceError::Message(
            "Shortcut is empty. Record a key combination or disable global hotkeys.".into(),
        ));
    }

    let mut modifiers = MOD_NOREPEAT;
    let mut key: Option<&str> = None;
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmdorctrl" | "commandorcontrol" => modifiers |= MOD_CONTROL,
            "alt" | "option" => modifiers |= MOD_ALT,
            "shift" => modifiers |= MOD_SHIFT,
            "win" | "super" | "meta" | "cmd" | "command" => modifiers |= MOD_WIN,
            _ => {
                if key.is_some() {
                    return Err(DiscordServiceError::Message(format!(
                        "'{input}' has more than one non-modifier key"
                    )));
                }
                key = Some(part);
            }
        }
    }

    let Some(key) = key else {
        return Err(DiscordServiceError::Message(format!(
            "'{input}' is missing a non-modifier key"
        )));
    };
    let vk = virtual_key(key).ok_or_else(|| {
        DiscordServiceError::Message(format!("'{input}' uses an unsupported key '{key}'"))
    })?;

    if modifiers == MOD_NOREPEAT {
        return Err(DiscordServiceError::Message(format!(
            "'{input}' needs at least one modifier (Ctrl, Alt, Shift, or Win)"
        )));
    }

    Ok(ParsedHotkey {
        original: input.to_string(),
        modifiers,
        vk,
    })
}

fn virtual_key(key: &str) -> Option<u32> {
    let upper = key.to_ascii_uppercase();
    if upper.len() == 1 {
        let ch = upper.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(ch as u32);
        }
    }
    if let Some(rest) = upper.strip_prefix('F') {
        if let Ok(number) = rest.parse::<u32>() {
            if (1..=24).contains(&number) {
                return Some(0x70 + (number - 1));
            }
        }
    }
    match upper.as_str() {
        "SPACE" => Some(0x20),
        "TAB" => Some(0x09),
        "ESC" | "ESCAPE" => Some(0x1B),
        "INSERT" => Some(0x2D),
        "DELETE" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" => Some(0x21),
        "PAGEDOWN" => Some(0x22),
        "LEFT" => Some(0x25),
        "UP" => Some(0x26),
        "RIGHT" => Some(0x27),
        "DOWN" => Some(0x28),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_voice_isolation_hotkey() {
        let parsed = parse_hotkey("Ctrl+Alt+F9").unwrap();
        assert_eq!(parsed.vk, 0x78);
        assert_eq!(parsed.modifiers & MOD_CONTROL, MOD_CONTROL);
        assert_eq!(parsed.modifiers & MOD_ALT, MOD_ALT);
        assert_eq!(parsed.modifiers & MOD_NOREPEAT, MOD_NOREPEAT);
    }

    #[test]
    fn parses_default_studio_hotkey() {
        let parsed = parse_hotkey("ctrl+alt+f10").unwrap();
        assert_eq!(parsed.vk, 0x79);
    }

    #[test]
    fn rejects_empty_and_unmodified_shortcuts() {
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("F9").is_err());
        assert!(parse_hotkey("Ctrl+Alt").is_err());
    }
}
