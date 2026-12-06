//! The global summon shortcut: parsing it, recording it, registering it.

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;

/// Register the saved summon shortcut, reporting whether it took.
pub(crate) fn register_hotkey(text: &str) -> (Option<GlobalHotKeyManager>, Option<HotKey>, bool) {
    let manager = GlobalHotKeyManager::new().ok();
    let Some(hotkey) = hotkey_from_text(text) else {
        return (manager, None, false);
    };
    let ok = match manager.as_ref() {
        Some(manager) => manager.register(hotkey).is_ok(),
        None => false,
    };
    (manager, Some(hotkey), ok)
}

/// Parse `ctrl+alt+space` into a global hotkey.
pub(crate) fn hotkey_from_text(text: &str) -> Option<HotKey> {
    let mut modifiers = Modifiers::empty();
    let mut code = None;
    for part in text.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "alt" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            "win" | "super" | "meta" => modifiers |= Modifiers::SUPER,
            other => code = code_for(other),
        }
    }
    Some(HotKey::new(Some(modifiers), code?))
}

/// `Ctrl + Alt + Space` from `ctrl+alt+space`.
pub(crate) fn pretty_hotkey(text: &str) -> String {
    text.split('+')
        .map(|part| {
            let part = part.trim();
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn code_for(name: &str) -> Option<Code> {
    use Code::*;
    Some(match name {
        "space" => Space,
        "enter" => Enter,
        "tab" => Tab,
        "escape" => Escape,
        "a" => KeyA,
        "b" => KeyB,
        "c" => KeyC,
        "d" => KeyD,
        "e" => KeyE,
        "f" => KeyF,
        "g" => KeyG,
        "h" => KeyH,
        "i" => KeyI,
        "j" => KeyJ,
        "k" => KeyK,
        "l" => KeyL,
        "m" => KeyM,
        "n" => KeyN,
        "o" => KeyO,
        "p" => KeyP,
        "q" => KeyQ,
        "r" => KeyR,
        "s" => KeyS,
        "t" => KeyT,
        "u" => KeyU,
        "v" => KeyV,
        "w" => KeyW,
        "x" => KeyX,
        "y" => KeyY,
        "z" => KeyZ,
        "0" => Digit0,
        "1" => Digit1,
        "2" => Digit2,
        "3" => Digit3,
        "4" => Digit4,
        "5" => Digit5,
        "6" => Digit6,
        "7" => Digit7,
        "8" => Digit8,
        "9" => Digit9,
        "f1" => F1,
        "f2" => F2,
        "f3" => F3,
        "f4" => F4,
        "f5" => F5,
        "f6" => F6,
        "f7" => F7,
        "f8" => F8,
        "f9" => F9,
        "f10" => F10,
        "f11" => F11,
        "f12" => F12,
        _ => return None,
    })
}

/// `ctrl+alt+r` from a captured press, when it can be a global shortcut.
pub(crate) fn hotkey_text(modifiers: &egui::Modifiers, key: egui::Key) -> Option<String> {
    // Without Ctrl or Alt a global shortcut would swallow ordinary typing.
    if !(modifiers.ctrl || modifiers.alt) {
        return None;
    }
    let name = hotkey_key_name(key)?;
    let mut parts = Vec::with_capacity(4);
    if modifiers.ctrl {
        parts.push("ctrl");
    }
    if modifiers.alt {
        parts.push("alt");
    }
    if modifiers.shift {
        parts.push("shift");
    }
    parts.push(name);
    Some(parts.join("+"))
}

/// The name `code_for` and `hotkey_from_text` know a key by, if any.
fn hotkey_key_name(key: egui::Key) -> Option<&'static str> {
    use egui::Key;
    Some(match key {
        Key::Space => "space",
        Key::Enter => "enter",
        Key::Tab => "tab",
        Key::A => "a",
        Key::B => "b",
        Key::C => "c",
        Key::D => "d",
        Key::E => "e",
        Key::F => "f",
        Key::G => "g",
        Key::H => "h",
        Key::I => "i",
        Key::J => "j",
        Key::K => "k",
        Key::L => "l",
        Key::M => "m",
        Key::N => "n",
        Key::O => "o",
        Key::P => "p",
        Key::Q => "q",
        Key::R => "r",
        Key::S => "s",
        Key::T => "t",
        Key::U => "u",
        Key::V => "v",
        Key::W => "w",
        Key::X => "x",
        Key::Y => "y",
        Key::Z => "z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(ctrl: bool, alt: bool, shift: bool) -> egui::Modifiers {
        egui::Modifiers {
            alt,
            ctrl,
            shift,
            mac_cmd: false,
            command: ctrl,
        }
    }

    #[test]
    fn a_captured_press_becomes_a_registrable_shortcut() {
        let text = hotkey_text(&pressed(true, true, false), egui::Key::R).unwrap();
        assert_eq!(text, "ctrl+alt+r");
        assert!(hotkey_from_text(&text).is_some());
        assert_eq!(pretty_hotkey(&text), "Ctrl + Alt + R");

        for key in [
            egui::Key::Space,
            egui::Key::Enter,
            egui::Key::Tab,
            egui::Key::Num0,
            egui::Key::Num9,
            egui::Key::F1,
            egui::Key::F12,
        ] {
            let text = hotkey_text(&pressed(true, false, true), key).unwrap();
            assert!(text.starts_with("ctrl+shift+"), "{text}");
            assert!(hotkey_from_text(&text).is_some(), "{text}");
        }
    }

    #[test]
    fn a_press_without_ctrl_or_alt_is_refused() {
        assert!(hotkey_text(&pressed(false, false, false), egui::Key::R).is_none());
        assert!(hotkey_text(&pressed(false, false, true), egui::Key::R).is_none());
        assert!(hotkey_text(&pressed(true, true, false), egui::Key::ArrowDown).is_none());
    }
}
