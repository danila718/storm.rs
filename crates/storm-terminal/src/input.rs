//! Terminal protocols, independent of the window system.
#[derive(Clone, Copy, Debug, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
}
impl Modifiers {
    fn parameter(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.control)
    }
}

/// Printable text without modifiers is delivered by the native text input/IME.
pub fn key(key: &str, modifiers: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let parameter = modifiers.parameter();
    let letter = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(letter) = letter {
        return Some(
            if parameter > 1 {
                format!("\x1b[1;{parameter}{letter}")
            } else if app_cursor || key.starts_with('f') {
                format!("\x1bO{letter}")
            } else {
                format!("\x1b[{letter}")
            }
            .into_bytes(),
        );
    }
    let number = match key {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    };
    if let Some(number) = number {
        return Some(
            if parameter > 1 {
                format!("\x1b[{number};{parameter}~")
            } else {
                format!("\x1b[{number}~")
            }
            .into_bytes(),
        );
    }
    let mut bytes = match key {
        "enter" => vec![b'\r'],
        "backspace" => vec![if modifiers.control { 8 } else { 127 }],
        "tab" if modifiers.shift => return Some(b"\x1b[Z".to_vec()),
        "tab" => vec![b'\t'],
        "escape" => vec![27],
        "space" if modifiers.control => vec![0],
        _ if modifiers.control && key.len() == 1 => {
            let byte = key.as_bytes()[0].to_ascii_uppercase();
            vec![match byte {
                b'@'..=b'_' => byte & 31,
                b' ' | b'2' => 0,
                b'3' => 27,
                b'4' => 28,
                b'5' => 29,
                b'6' => 30,
                b'7' | b'/' => 31,
                b'8' | b'?' => 127,
                _ => return None,
            }]
        }
        _ if modifiers.alt && key.chars().count() == 1 => key.as_bytes().to_vec(),
        _ => return None,
    };
    if modifiers.alt {
        bytes.insert(0, 27);
    }
    Some(bytes)
}

pub fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    // ESC could terminate bracketed paste and turn pasted text into terminal input.
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace(['\x1b', '\0'], "");
    if bracketed {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace('\n', "\r").into_bytes()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MouseMode {
    pub click: bool,
    pub drag: bool,
    pub motion: bool,
    pub sgr: bool,
    pub utf8: bool,
}
impl MouseMode {
    pub fn enabled(self) -> bool {
        self.click || self.drag || self.motion
    }
    /// button: left=0, middle=1, right=2, none=3, wheel up/down=64/65.
    pub fn report(
        self,
        button: u8,
        column: usize,
        row: usize,
        release: bool,
        moving: bool,
        modifiers: Modifiers,
    ) -> Option<Vec<u8>> {
        if !self.enabled() || (moving && !(self.motion || self.drag && button != 3)) {
            return None;
        }
        let flags = u8::from(modifiers.shift) * 4
            + u8::from(modifiers.alt) * 8
            + u8::from(modifiers.control) * 16
            + u8::from(moving) * 32;
        if self.sgr {
            return Some(
                format!(
                    "\x1b[<{};{};{}{}",
                    button + flags,
                    column + 1,
                    row + 1,
                    if release { 'm' } else { 'M' }
                )
                .into_bytes(),
            );
        }
        let code = if release { 3 } else { button } + flags;
        if self.utf8 {
            let mut text = format!("\x1b[M{}", char::from(code + 32));
            text.push(char::from_u32(u32::try_from(column).ok()? + 33)?);
            text.push(char::from_u32(u32::try_from(row).ok()? + 33)?);
            Some(text.into_bytes())
        } else if column < 223 && row < 223 {
            Some(vec![
                27,
                b'[',
                b'M',
                code + 32,
                column as u8 + 33,
                row as u8 + 33,
            ])
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_and_paste_follow_terminal_protocols() {
        assert_eq!(key("up", Modifiers::default(), true).unwrap(), b"\x1bOA");
        assert_eq!(
            key(
                "left",
                Modifiers {
                    control: true,
                    ..Default::default()
                },
                true
            )
            .unwrap(),
            b"\x1b[1;5D"
        );
        assert_eq!(
            key(
                "c",
                Modifiers {
                    control: true,
                    ..Default::default()
                },
                false
            )
            .unwrap(),
            [3]
        );
        assert_eq!(
            key("f12", Modifiers::default(), false).unwrap(),
            b"\x1b[24~"
        );
        assert_eq!(key("x", Modifiers::default(), false), None);
        assert_eq!(
            paste("a\r\n猫\x1b[201~", true),
            "\x1b[200~a\n猫[201~\x1b[201~".as_bytes()
        );
        assert_eq!(paste("a\nb", false), b"a\rb");
    }
    #[test]
    fn mouse_obeys_tracking_modes_and_coordinate_limits() {
        let mode = MouseMode {
            click: true,
            sgr: true,
            ..Default::default()
        };
        assert_eq!(
            mode.report(0, 9, 3, false, false, Modifiers::default())
                .unwrap(),
            b"\x1b[<0;10;4M"
        );
        assert_eq!(
            mode.report(0, 9, 3, true, false, Modifiers::default())
                .unwrap(),
            b"\x1b[<0;10;4m"
        );
        assert!(
            mode.report(0, 9, 3, false, true, Modifiers::default())
                .is_none()
        );
        assert!(
            MouseMode { sgr: false, ..mode }
                .report(0, 250, 0, false, false, Modifiers::default())
                .is_none()
        );
    }
}
