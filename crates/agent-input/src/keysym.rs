use agent_types::ModifierKey;

#[must_use]
pub const fn modifier_to_x11_keysym(modifier: ModifierKey) -> i32 {
    match modifier {
        ModifierKey::Ctrl => 0xffe3,  // XK_Control_L
        ModifierKey::Shift => 0xffe1, // XK_Shift_L
        ModifierKey::Alt => 0xffe9,   // XK_Alt_L
        ModifierKey::Super => 0xffeb, // XK_Super_L
    }
}

#[must_use]
pub fn char_to_x11_keysym(ch: char) -> Option<i32> {
    match ch {
        '\n' | '\r' => Some(0xff0d), // XK_Return
        '\t' => Some(0xff09),        // XK_Tab
        '\u{0008}' => Some(0xff08),  // XK_BackSpace
        '\u{001b}' => Some(0xff1b),  // XK_Escape
        ' '..='~' => Some(ch as i32),
        c if (c as u32) >= 0x0100 => i32::try_from(0x0100_0000_u32 | (c as u32)).ok(),
        _ => None,
    }
}

#[must_use]
pub fn named_key_to_x11_keysym(name: &str) -> Option<i32> {
    match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(0xff0d),
        "esc" | "escape" => Some(0xff1b),
        "tab" => Some(0xff09),
        "backspace" => Some(0xff08),
        "space" => Some(0x0020),
        "delete" | "del" => Some(0xffff),
        "home" => Some(0xff50),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        "pageup" | "page_up" => Some(0xff55),
        "pagedown" | "page_down" => Some(0xff56),
        "end" => Some(0xff57),
        "f1" => Some(0xffbe),
        "f2" => Some(0xffbf),
        "f3" => Some(0xffc0),
        "f4" => Some(0xffc1),
        "f5" => Some(0xffc2),
        "f6" => Some(0xffc3),
        "f7" => Some(0xffc4),
        "f8" => Some(0xffc5),
        "f9" => Some(0xffc6),
        "f10" => Some(0xffc7),
        "f11" => Some(0xffc8),
        "f12" => Some(0xffc9),
        _ => {
            let mut chars = name.chars();
            let first = chars.next()?;
            if chars.next().is_none() {
                char_to_x11_keysym(first)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_ascii_unicode_and_named_keysyms() {
        assert_eq!(char_to_x11_keysym('a'), Some(0x61));
        assert_eq!(char_to_x11_keysym('\n'), Some(0xff0d));
        assert_eq!(char_to_x11_keysym('அ'), Some(0x0100_0b85));
        assert_eq!(named_key_to_x11_keysym("Escape"), Some(0xff1b));
        assert_eq!(named_key_to_x11_keysym("c"), Some(0x63));
        assert_eq!(modifier_to_x11_keysym(ModifierKey::Ctrl), 0xffe3);
    }
}
