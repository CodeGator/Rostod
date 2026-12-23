//! The global summon shortcut: parsing it, recording it, registering it.

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;

/// Register the saved summon shortcut, reporting whether it took.
pub fn register_hotkey(text: &str) -> (Option<GlobalHotKeyManager>, Option<HotKey>, bool) {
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
pub fn hotkey_from_text(text: &str) -> Option<HotKey> {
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
pub fn pretty_hotkey(text: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_in_text_form_registers_and_reads_back() {
        for text in ["ctrl+alt+space", "ctrl+shift+r", "alt+f2", "ctrl+0"] {
            assert!(hotkey_from_text(text).is_some(), "{text}");
        }
        assert!(hotkey_from_text("ctrl+alt+nothing").is_none());
        assert_eq!(pretty_hotkey("ctrl+alt+r"), "Ctrl + Alt + R");
    }

    #[test]
    fn a_shortcut_needs_a_key_and_only_a_known_one() {
        for text in [
            "",
            "ctrl",
            "ctrl+alt",
            "ctrl+alt+",
            "+",
            "ctrl+alt+nothing",
            "ctrl+a+zzz",
        ] {
            assert!(hotkey_from_text(text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn a_shortcut_is_read_without_regard_to_case_spacing_or_order() {
        let canonical = hotkey_from_text("ctrl+alt+d").unwrap();
        for text in [
            "CTRL+ALT+D",
            " Ctrl + Alt + D ",
            "alt+ctrl+d",
            "control+alt+d",
        ] {
            assert_eq!(hotkey_from_text(text), Some(canonical), "{text:?}");
        }
        assert_ne!(hotkey_from_text("ctrl+d"), Some(canonical));
        assert_ne!(hotkey_from_text("win+d"), hotkey_from_text("ctrl+d"));
    }

    #[test]
    fn a_shortcut_is_shown_in_words_even_when_it_is_odd() {
        assert_eq!(pretty_hotkey(""), "");
        assert_eq!(pretty_hotkey("space"), "Space");
        assert_eq!(pretty_hotkey("win + f12"), "Win + F12");
    }
}
