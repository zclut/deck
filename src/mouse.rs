//! Mouse events for programs that ask for them (vim, htop, less…):
//! xterm encodings, filtered by the mode the program turned on.

use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use vt100::{MouseProtocolEncoding, MouseProtocolMode};

/// Bytes for `ev` at (`col`, `row`) inside the program's screen (0-based),
/// or None when the program's mode does not want this kind of event.
pub fn encode(
    ev: &MouseEvent,
    col: u16,
    row: u16,
    mode: MouseProtocolMode,
    encoding: MouseProtocolEncoding,
) -> Option<Vec<u8>> {
    use MouseProtocolMode as M;
    let button = |b: MouseButton| match b {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    // (button code, is release)
    let (mut code, release) = match ev.kind {
        MouseEventKind::Down(b) => (button(b), false),
        MouseEventKind::Up(b) => match mode {
            M::PressRelease | M::ButtonMotion | M::AnyMotion => (button(b), true),
            _ => return None,
        },
        MouseEventKind::Drag(b) => match mode {
            M::ButtonMotion | M::AnyMotion => (button(b) + 32, false),
            _ => return None,
        },
        MouseEventKind::Moved => match mode {
            M::AnyMotion => (3 + 32, false),
            _ => return None,
        },
        MouseEventKind::ScrollUp => (64, false),
        MouseEventKind::ScrollDown => (65, false),
        MouseEventKind::ScrollLeft => (66, false),
        MouseEventKind::ScrollRight => (67, false),
    };
    if mode == M::None {
        return None;
    }
    if ev.modifiers.contains(KeyModifiers::SHIFT) {
        code += 4;
    }
    if ev.modifiers.contains(KeyModifiers::ALT) {
        code += 8;
    }
    if ev.modifiers.contains(KeyModifiers::CONTROL) {
        code += 16;
    }
    let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);
    match encoding {
        MouseProtocolEncoding::Sgr => {
            let end = if release { 'm' } else { 'M' };
            Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes())
        }
        MouseProtocolEncoding::Default | MouseProtocolEncoding::Utf8 => {
            // Old encodings report a release as button 3.
            let code = if release { 3 | (code & !3) } else { code };
            let mut out = b"\x1b[M".to_vec();
            out.push((32 + code) as u8);
            for v in [x, y] {
                let v = v + 32;
                if encoding == MouseProtocolEncoding::Default {
                    // Positions past 223 cannot be sent.
                    out.push(u8::try_from(v).ok()?);
                } else {
                    let c = char::from_u32(v)?;
                    let mut buf = [0; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
            Some(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MouseProtocolEncoding as E;
    use MouseProtocolMode as M;

    fn ev(kind: MouseEventKind, mods: KeyModifiers) -> MouseEvent {
        MouseEvent { kind, column: 0, row: 0, modifiers: mods }
    }

    #[test]
    fn sgr_press_release_drag_and_wheel() {
        let none = KeyModifiers::NONE;
        let down = ev(MouseEventKind::Down(MouseButton::Left), none);
        let up = ev(MouseEventKind::Up(MouseButton::Left), none);
        let drag = ev(MouseEventKind::Drag(MouseButton::Right), none);
        assert_eq!(encode(&down, 4, 9, M::PressRelease, E::Sgr).unwrap(), b"\x1b[<0;5;10M");
        assert_eq!(encode(&up, 4, 9, M::PressRelease, E::Sgr).unwrap(), b"\x1b[<0;5;10m");
        assert_eq!(encode(&drag, 0, 0, M::ButtonMotion, E::Sgr).unwrap(), b"\x1b[<34;1;1M");
        let wheel = ev(MouseEventKind::ScrollDown, KeyModifiers::CONTROL);
        assert_eq!(encode(&wheel, 0, 0, M::Press, E::Sgr).unwrap(), b"\x1b[<81;1;1M");
    }

    #[test]
    fn mode_filters_events() {
        let none = KeyModifiers::NONE;
        let up = ev(MouseEventKind::Up(MouseButton::Left), none);
        let moved = ev(MouseEventKind::Moved, none);
        let drag = ev(MouseEventKind::Drag(MouseButton::Left), none);
        let down = ev(MouseEventKind::Down(MouseButton::Left), none);
        assert!(encode(&down, 0, 0, M::None, E::Sgr).is_none());
        assert!(encode(&up, 0, 0, M::Press, E::Sgr).is_none());
        assert!(encode(&drag, 0, 0, M::PressRelease, E::Sgr).is_none());
        assert!(encode(&moved, 0, 0, M::ButtonMotion, E::Sgr).is_none());
        assert_eq!(encode(&moved, 1, 1, M::AnyMotion, E::Sgr).unwrap(), b"\x1b[<35;2;2M");
    }

    #[test]
    fn x10_and_utf8() {
        let none = KeyModifiers::NONE;
        let down = ev(MouseEventKind::Down(MouseButton::Middle), KeyModifiers::SHIFT);
        assert_eq!(encode(&down, 2, 3, M::Press, E::Default).unwrap(), vec![0x1b, b'[', b'M', 32 + 5, 32 + 3, 32 + 4]);
        let up = ev(MouseEventKind::Up(MouseButton::Right), none);
        assert_eq!(encode(&up, 0, 0, M::PressRelease, E::Default).unwrap(), vec![0x1b, b'[', b'M', 32 + 3, 33, 33]);
        let far = ev(MouseEventKind::Down(MouseButton::Left), none);
        assert!(encode(&far, 300, 0, M::Press, E::Default).is_none());
        let utf = encode(&far, 300, 0, M::Press, E::Utf8).unwrap();
        assert_eq!(&utf[..4], b"\x1b[M ");
        assert_eq!(std::str::from_utf8(&utf[4..]).unwrap(), "\u{14d}!");
    }
}
