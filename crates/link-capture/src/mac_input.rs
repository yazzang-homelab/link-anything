//! What macOS expects from the program that sends input events, and other systems work out
//! themselves. There are no system calls here, so the tests run everywhere.

use std::time::{Duration, Instant};

use link_protocol::{DisplayInfo, KeyModifiers, MouseBtn};

/// The default of `NSEvent.doubleClickInterval`.
const MULTI_CLICK_TIME: Duration = Duration::from_millis(500);
/// How far apart the clicks of a double click may be, in points.
const MULTI_CLICK_DISTANCE: f64 = 5.0;
/// CGEventKeyboardSetUnicodeString ignores what is longer, counted in UTF-16 units.
const LONGEST_TEXT: usize = 20;

/// A press of a mouse button. The drags that follow and the release belong to the same click.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Click {
    pub(crate) button: MouseBtn,
    /// 2 for a double click, 3 for a triple click.
    pub(crate) count: i64,
    /// Not 0, or else some input methods do not notice the click and keep composing.
    pub(crate) number: i64,
}

#[derive(Debug, Default)]
pub(crate) struct Clicks {
    held: Vec<Click>,
    last: Option<(Click, Instant, (f64, f64))>,
}

impl Clicks {
    pub(crate) fn press(&mut self, button: MouseBtn, at: (f64, f64), now: Instant) -> Click {
        let (mut count, mut number) = (1, 1);
        if let Some((last, time, place)) = self.last {
            // The field for the number has 16 bits.
            number = last.number % i64::from(i16::MAX) + 1;
            if last.button == button
                && now.saturating_duration_since(time) <= MULTI_CLICK_TIME
                && (at.0 - place.0).abs() <= MULTI_CLICK_DISTANCE
                && (at.1 - place.1).abs() <= MULTI_CLICK_DISTANCE
            {
                count = last.count + 1;
            }
        }
        let click = Click {
            button,
            count,
            number,
        };
        self.last = Some((click, now, at));
        self.held.retain(|held| held.button != button);
        self.held.push(click);
        click
    }

    pub(crate) fn release(&mut self, button: MouseBtn) -> Click {
        match self.held.iter().position(|held| held.button == button) {
            Some(index) => self.held.remove(index),
            None => Click {
                button,
                count: 1,
                number: 1,
            },
        }
    }

    /// The click that a movement of the pointer belongs to, while a button is down.
    pub(crate) fn dragging(&self) -> Option<Click> {
        self.held.first().copied()
    }
}

/// The modifier keys that are down, and the modifiers that an event has to carry.
#[derive(Debug, Default)]
pub(crate) struct Modifiers {
    held: Vec<u16>,
    now: KeyModifiers,
}

impl Modifiers {
    /// `reported` comes with the key event from the viewer. It is not reliable for the modifier keys
    /// themselves: when a viewer disconnects, keys are released with the modifiers of their press.
    pub(crate) fn on_key(&mut self, key: u16, down: bool, reported: KeyModifiers) {
        self.now = reported;
        let (pair, modifier) = match key {
            0x38 | 0x3C => ([0x38, 0x3C], &mut self.now.shift),
            0x3B | 0x3E => ([0x3B, 0x3E], &mut self.now.ctrl),
            0x3A | 0x3D => ([0x3A, 0x3D], &mut self.now.alt),
            0x37 | 0x36 => ([0x37, 0x36], &mut self.now.meta),
            _ => return,
        };
        self.held.retain(|&held| held != key);
        if down {
            self.held.push(key);
        }
        *modifier = self.held.iter().any(|held| pair.contains(held));
    }

    pub(crate) fn now(&self) -> KeyModifiers {
        self.now
    }
}

/// A part of a text to type.
#[derive(Debug, PartialEq)]
pub(crate) enum Typed<'a> {
    Text(&'a str),
    Return,
    Tab,
}

/// Splits a text into parts that fit into one key event each. Line ends and tabs are keys of their
/// own, because an event that begins with one types nothing.
pub(crate) fn split_text(text: &str) -> Vec<Typed<'_>> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let mut length = first.len_utf8();
        match first {
            '\r' if rest[length..].starts_with('\n') => {
                parts.push(Typed::Return);
                length += 1;
            }
            '\r' | '\n' => parts.push(Typed::Return),
            '\t' => parts.push(Typed::Tab),
            _ if first.is_control() => {}
            _ => {
                let mut units = 0;
                length = rest
                    .char_indices()
                    .find(|(_, c)| {
                        units += c.len_utf16();
                        units > LONGEST_TEXT || c.is_control()
                    })
                    .map_or(rest.len(), |(end, _)| end);
                parts.push(Typed::Text(&rest[..length]));
            }
        }
        rest = &rest[length..];
    }
    parts
}

/// The closest point that is on a display. Without this, a pointer that was pushed against the edge
/// would have to come back all the way.
pub(crate) fn keep_on_displays(displays: &[DisplayInfo], (x, y): (f64, f64)) -> (f64, f64) {
    let distance = |p: &(f64, f64)| (p.0 - x).powi(2) + (p.1 - y).powi(2);
    displays
        .iter()
        .map(|d| {
            let (left, top) = (f64::from(d.x), f64::from(d.y));
            (
                x.clamp(left, left + f64::from(d.width.saturating_sub(1))),
                y.clamp(top, top + f64::from(d.height.saturating_sub(1))),
            )
        })
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap_or((x, y))
}

/// Virtual key codes from `HIToolbox/Events.h`.
pub(crate) fn web_code_to_macos_vk(code: &str) -> Option<u16> {
    Some(match code {
        "KeyA" => 0x00,
        "KeyS" => 0x01,
        "KeyD" => 0x02,
        "KeyF" => 0x03,
        "KeyH" => 0x04,
        "KeyG" => 0x05,
        "KeyZ" => 0x06,
        "KeyX" => 0x07,
        "KeyC" => 0x08,
        "KeyV" => 0x09,
        "KeyB" => 0x0B,
        "KeyQ" => 0x0C,
        "KeyW" => 0x0D,
        "KeyE" => 0x0E,
        "KeyR" => 0x0F,
        "KeyY" => 0x10,
        "KeyT" => 0x11,
        "Digit1" => 0x12,
        "Digit2" => 0x13,
        "Digit3" => 0x14,
        "Digit4" => 0x15,
        "Digit6" => 0x16,
        "Digit5" => 0x17,
        "Equal" => 0x18,
        "Digit9" => 0x19,
        "Digit7" => 0x1A,
        "Minus" => 0x1B,
        "Digit8" => 0x1C,
        "Digit0" => 0x1D,
        "BracketRight" => 0x1E,
        "KeyO" => 0x1F,
        "KeyU" => 0x20,
        "BracketLeft" => 0x21,
        "KeyI" => 0x22,
        "KeyP" => 0x23,
        "Enter" => 0x24,
        "KeyL" => 0x25,
        "KeyJ" => 0x26,
        "Quote" => 0x27,
        "KeyK" => 0x28,
        "Semicolon" => 0x29,
        "Backslash" => 0x2A,
        "Comma" => 0x2B,
        "Slash" => 0x2C,
        "KeyN" => 0x2D,
        "KeyM" => 0x2E,
        "Period" => 0x2F,
        "Tab" => 0x30,
        "Space" => 0x31,
        "Backquote" => 0x32,
        "Backspace" => 0x33,
        "Escape" => 0x35,
        "MetaRight" => 0x36,
        "MetaLeft" => 0x37,
        "ShiftLeft" => 0x38,
        "CapsLock" => 0x39,
        "AltLeft" => 0x3A,
        "ControlLeft" => 0x3B,
        "ShiftRight" => 0x3C,
        "AltRight" => 0x3D,
        "ControlRight" => 0x3E,
        "F1" => 0x7A,
        "F2" => 0x78,
        "F3" => 0x63,
        "F4" => 0x76,
        "F5" => 0x60,
        "F6" => 0x61,
        "F7" => 0x62,
        "F8" => 0x64,
        "F9" => 0x65,
        "F10" => 0x6D,
        "F11" => 0x67,
        "F12" => 0x6F,
        "Delete" => 0x75,
        "Home" => 0x73,
        "End" => 0x77,
        "PageUp" => 0x74,
        "PageDown" => 0x79,
        "ArrowLeft" => 0x7B,
        "ArrowRight" => 0x7C,
        "ArrowDown" => 0x7D,
        "ArrowUp" => 0x7E,
        "Numpad0" => 0x52,
        "Numpad1" => 0x53,
        "Numpad2" => 0x54,
        "Numpad3" => 0x55,
        "Numpad4" => 0x56,
        "Numpad5" => 0x57,
        "Numpad6" => 0x58,
        "Numpad7" => 0x59,
        "Numpad8" => 0x5B,
        "Numpad9" => 0x5C,
        "NumpadDecimal" => 0x41,
        "NumpadMultiply" => 0x43,
        "NumpadAdd" => 0x45,
        "NumpadDivide" => 0x4B,
        "NumpadEnter" => 0x4C,
        "NumpadSubtract" => 0x4E,
        "NumpadEqual" => 0x51,
        "NumpadComma" => 0x5F,
        "IntlBackslash" => 0x0A,
        "IntlYen" => 0x5D,
        "IntlRo" => 0x5E,
        "Lang1" => 0x68,
        "Lang2" => 0x66,
        "F16" => 0x6A,
        "F17" => 0x40,
        "F18" => 0x4F,
        "F19" => 0x50,
        "F20" => 0x5A,
        // The same keys that a PC keyboard gets on a Mac (Cosmo_USB2ADB.c in IOHIDFamily).
        "PrintScreen" | "F13" => 0x69,
        "ScrollLock" | "F14" => 0x6B,
        "Pause" | "F15" => 0x71,
        "Insert" => 0x72,
        "NumLock" => 0x47,
        "ContextMenu" => 0x6E,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: (f64, f64) = (100.0, 100.0);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn counts_clicks_in_a_row() {
        let start = Instant::now();
        let mut clicks = Clicks::default();
        let mut click = |button, at, time| {
            let press = clicks.press(button, at, start + ms(time));
            assert_eq!(clicks.dragging(), Some(press));
            assert_eq!(clicks.release(button), press);
            assert_eq!(clicks.dragging(), None);
            (press.count, press.number)
        };
        use MouseBtn::{Left, Right};
        assert_eq!(click(Left, HERE, 0), (1, 1));
        assert_eq!(click(Left, HERE, 200), (2, 2));
        assert_eq!(click(Left, (103.0, 98.0), 400), (3, 3));
        // Too late, too far away, another button.
        assert_eq!(click(Left, HERE, 1000), (1, 4));
        assert_eq!(click(Left, (100.0, 117.0), 1100), (1, 5));
        assert_eq!(click(Right, (100.0, 117.0), 1200), (1, 6));
        assert_eq!(click(Left, (100.0, 117.0), 1300), (1, 7));
    }

    #[test]
    fn a_drag_belongs_to_the_click_that_started_it() {
        let now = Instant::now();
        let mut clicks = Clicks::default();
        clicks.press(MouseBtn::Left, HERE, now);
        clicks.release(MouseBtn::Left);
        // Double click and hold: selects whole words.
        let left = clicks.press(MouseBtn::Left, HERE, now + ms(100));
        assert_eq!(left.count, 2);
        let right = clicks.press(MouseBtn::Right, HERE, now + ms(150));
        assert_eq!(clicks.dragging(), Some(left));
        assert_eq!(clicks.release(MouseBtn::Left), left);
        assert_eq!(clicks.dragging(), Some(right));
        // Pressed twice, because a release got lost.
        clicks.press(MouseBtn::Right, HERE, now + ms(5000));
        clicks.release(MouseBtn::Right);
        assert_eq!(clicks.dragging(), None);
        // The host releases all buttons when a viewer leaves, pressed or not.
        assert_eq!(clicks.release(MouseBtn::Middle).count, 1);
    }

    #[test]
    fn click_numbers_fit_and_are_never_zero() {
        let mut clicks = Clicks::default();
        let now = Instant::now();
        for _ in 0..70_000 {
            let click = clicks.press(MouseBtn::Left, HERE, now);
            assert!((1..=i64::from(i16::MAX)).contains(&click.number));
        }
    }

    #[test]
    fn a_released_modifier_is_not_reported_any_more() {
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        let none = KeyModifiers::default();
        let mut modifiers = Modifiers::default();
        modifiers.on_key(0x38, true, none);
        assert_eq!(modifiers.now(), shift);
        // The host releases the key of a viewer that left.
        modifiers.on_key(0x38, false, shift);
        assert_eq!(modifiers.now(), none);

        // The other Shift key is still down.
        modifiers.on_key(0x38, true, shift);
        modifiers.on_key(0x3C, true, shift);
        modifiers.on_key(0x3C, false, shift);
        assert_eq!(modifiers.now(), shift);
        modifiers.on_key(0x38, false, none);
        assert_eq!(modifiers.now(), none);

        // Buttons on a phone send a shortcut without the modifier key.
        modifiers.on_key(0x08, true, shift);
        assert_eq!(modifiers.now(), shift);
        modifiers.on_key(0x08, false, none);
        assert_eq!(modifiers.now(), none);
    }

    #[test]
    fn text_is_split_into_what_an_event_can_carry() {
        use Typed::{Return, Tab, Text};
        assert_eq!(split_text("안녕하세요"), [Text("안녕하세요")]);
        assert_eq!(split_text(""), []);
        assert_eq!(
            split_text("a\r\nb\n\n\tc\u{8}d\r"),
            [
                Text("a"),
                Return,
                Text("b"),
                Return,
                Return,
                Tab,
                Text("c"),
                Text("d"),
                Return
            ]
        );
        // 19 units, then an emoji that needs two: it must not be cut in half.
        let text = format!("{}😀{}", "x".repeat(19), "가".repeat(30));
        let parts = split_text(&text);
        let lengths: Vec<usize> = parts
            .iter()
            .map(|part| match part {
                Text(text) => text.encode_utf16().count(),
                _ => panic!("{part:?}"),
            })
            .collect();
        assert_eq!(lengths, [19, 20, 12]);
        let joined: String = parts
            .iter()
            .map(|part| match part {
                Text(text) => *text,
                _ => "",
            })
            .collect();
        assert_eq!(joined, text);
    }

    #[test]
    fn the_pointer_stays_on_a_display() {
        let display = |x: i32, y: i32, width: u32, height: u32| DisplayInfo {
            id: format!("{x}"),
            name: String::new(),
            width,
            height,
            x,
            y,
            scale: 2.0,
            primary: x == 0,
        };
        let displays = [display(0, 0, 1000, 800), display(1000, 200, 500, 400)];
        let keep = |x: f64, y: f64| keep_on_displays(&displays, (x, y));
        assert_eq!(keep(500.5, 400.0), (500.5, 400.0));
        assert_eq!(keep(-3000.0, 5000.0), (0.0, 799.0));
        assert_eq!(keep(1200.0, 300.0), (1200.0, 300.0));
        assert_eq!(keep(9000.0, 0.0), (1499.0, 200.0));
        // Next to the small display, but outside of both.
        assert_eq!(keep(1010.0, 100.0), (999.0, 100.0));
        assert_eq!(keep_on_displays(&[], (-5.0, 3.0)), (-5.0, 3.0));
    }

    #[test]
    fn number_pad_and_pc_keys_have_codes_of_their_own() {
        for (code, expected) in [
            ("Enter", 0x24),
            ("NumpadEnter", 0x4C),
            ("Numpad0", 0x52),
            ("Numpad7", 0x59),
            ("Numpad8", 0x5B),
            ("NumpadAdd", 0x45),
            ("Insert", 0x72),
            ("PrintScreen", 0x69),
            ("ContextMenu", 0x6E),
            ("IntlBackslash", 0x0A),
        ] {
            assert_eq!(web_code_to_macos_vk(code), Some(expected), "{code}");
        }
        assert_eq!(web_code_to_macos_vk("Nonsense"), None);
    }
}
