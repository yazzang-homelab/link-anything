//! The keymap of an X server: which key types which symbol, and unused keys for all other characters.

use std::collections::VecDeque;

const ISO_LEVEL3_SHIFT: u32 = 0xfe03;

/// Right Alt, `<RALT>`.
const RIGHT_ALT: u8 = 108;

/// A key and whether Shift has to be held.
pub(super) type Press = (u8, bool);

pub(super) struct Keymap {
    first_key: u8,
    /// Symbols per key: two levels of the first layout, two of the second one, then all others.
    columns: usize,
    symbols: Vec<u32>,
    /// Unused keys that got a symbol from us, the one that has not been needed for longest first.
    borrowed: VecDeque<(u8, u32)>,
}

impl Keymap {
    pub(super) fn new(first_key: u8, columns: u8, symbols: Vec<u32>) -> Self {
        Self {
            first_key,
            columns: usize::from(columns).max(1),
            symbols,
            borrowed: VecDeque::new(),
        }
    }

    /// Replaces the symbols after somebody changed the keymap.
    pub(super) fn update(&mut self, columns: u8, symbols: Vec<u32>) {
        self.columns = usize::from(columns).max(1);
        self.symbols = symbols;
        let mut borrowed = std::mem::take(&mut self.borrowed);
        borrowed.retain(|&(key, symbol)| self.row(key).first() == Some(&symbol));
        self.borrowed = borrowed;
    }

    fn row(&self, key: u8) -> &[u32] {
        let start = usize::from(key.saturating_sub(self.first_key)) * self.columns;
        self.symbols
            .get(start..start + self.columns)
            .unwrap_or_default()
    }

    fn keys(&self) -> impl Iterator<Item = u8> + '_ {
        (self.first_key..=u8::MAX).take(self.symbols.len() / self.columns)
    }

    /// The key that has `symbol` on one of its first two levels.
    pub(super) fn key_with(&self, symbol: u32) -> Option<u8> {
        self.keys()
            .find(|&key| self.row(key).iter().take(2).any(|&s| s == symbol))
    }

    /// The key at a position that the kernel calls `code`. X servers for Linux use the numbers of the
    /// kernel plus 8. Servers for remote desktops may not, which these keys tell in any layout.
    pub(super) fn key_at(&self, code: u16) -> Option<u8> {
        const BACKSPACE_RETURN_SPACE_UP: [(u8, u32); 4] =
            [(22, 0xff08), (36, 0xff0d), (65, 0x20), (111, 0xff52)];
        BACKSPACE_RETURN_SPACE_UP
            .iter()
            .all(|&(key, symbol)| self.row(key).first() == Some(&symbol))
            .then(|| u8::try_from(code + 8).ok())
            .flatten()
    }

    /// Layouts such as German or French type further characters with the right Alt key.
    pub(super) fn right_alt_is_altgr(&self) -> bool {
        self.row(RIGHT_ALT).contains(&ISO_LEVEL3_SHIFT)
    }

    /// How to type `symbol` while `layout` (0 or 1) is active.
    pub(super) fn press_for(&self, symbol: u32, layout: usize, caps_lock: bool) -> Option<Press> {
        if layout > 1 {
            // Not in the first four columns.
            return self.borrowed_key(symbol).map(|key| (key, false));
        }
        self.keys().find_map(|key| {
            let row = self.row(key);
            let levels = row
                .get(2 * layout..2 * layout + 2)
                .filter(|levels| levels.iter().any(|&s| s != 0))
                .or_else(|| row.get(..2))?;
            let shift = levels.iter().position(|&s| s == symbol)? == 1;
            let caps_matters = caps_lock && is_letter_pair(levels[0], levels[1]);
            Some((key, shift != caps_matters))
        })
    }

    fn borrowed_key(&self, symbol: u32) -> Option<u8> {
        self.borrowed
            .iter()
            .find(|(_, s)| *s == symbol)
            .map(|&(key, _)| key)
    }

    /// Programs look up what a key means a moment after it was pressed, so a borrowed key has to keep
    /// its symbol for a while after it was used.
    pub(super) fn just_used(&mut self, key: u8) {
        if let Some(i) = self.borrowed.iter().position(|&(k, _)| k == key) {
            let entry = self.borrowed.remove(i);
            self.borrowed.extend(entry);
        }
    }

    /// Gives `symbol` to an unused key. If there is none left, the borrowed key that was not used for
    /// longest changes its symbol, except for those in `busy`, which are still to be pressed.
    pub(super) fn borrow_key(&mut self, symbol: u32, busy: &[Press]) -> Option<u8> {
        let unused = self
            .keys()
            .find(|&key| self.row(key).iter().all(|&s| s == 0));
        let key = unused.or_else(|| {
            let free = self
                .borrowed
                .iter()
                .position(|&(key, _)| !busy.iter().any(|&(b, _)| b == key))?;
            Some(self.borrowed.remove(free)?.0)
        })?;
        let start = usize::from(key - self.first_key) * self.columns;
        for (i, s) in self.symbols[start..start + self.columns]
            .iter_mut()
            .enumerate()
        {
            *s = if i < 2 { symbol } else { 0 };
        }
        self.borrowed.push_back((key, symbol));
        Some(key)
    }

    pub(super) fn borrowed_keys(&self) -> impl Iterator<Item = u8> + '_ {
        self.borrowed.iter().map(|&(key, _)| key)
    }
}

/// X11 protocol, appendix A: Latin-1 characters are their own symbols, all others are 0x01000000 plus
/// their code point.
pub(super) fn symbol_of(ch: char) -> Option<u32> {
    match ch {
        '\n' | '\r' => Some(0xff0d),
        '\t' => Some(0xff09),
        ' '..='~' | '\u{a0}'..='\u{ff}' => Some(ch.into()),
        _ if ch.is_control() => None,
        _ => Some(0x0100_0000 | u32::from(ch)),
    }
}

/// Whether Caps Lock swaps the two levels.
fn is_letter_pair(lower: u32, upper: u32) -> bool {
    let character = |symbol: u32| char::from_u32(symbol & 0x00ff_ffff);
    match (character(lower), character(upper)) {
        (Some(l), Some(u)) => l != u && l.to_uppercase().eq([u]),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys that matter here, in the form in which an X server returns them.
    fn keymap(right_alt: u32) -> Keymap {
        const COLUMNS: usize = 7;
        let mut symbols = vec![0u32; 248 * COLUMNS];
        let mut set = |key: usize, row: &[u32]| {
            let start = (key - 8) * COLUMNS;
            symbols[start..start + row.len()].copy_from_slice(row);
        };
        // A layout in one group is repeated in the columns of the second one.
        set(22, &[0xff08, 0xff08, 0xff08, 0xff08]);
        set(36, &[0xff0d, 0, 0xff0d, 0]);
        set(65, &[0x20, 0, 0x20, 0]);
        set(111, &[0xff52, 0, 0xff52, 0]);
        set(11, &[0x32, 0x22, 0x32, 0x22, 0xb2]);
        set(38, &[0x61, 0x41, 0x61, 0x41]);
        set(108, &[right_alt, 0, right_alt, 0]);
        // Cyrillic as the second layout.
        set(24, &[0x71, 0x51, 0x6ca, 0x6ea]);
        for key in 112..=255 {
            set(key, &[0x1008_ff00 + key as u32]);
        }
        Keymap::new(8, COLUMNS as u8, symbols)
    }

    #[test]
    fn finds_keys_by_symbol_and_by_position() {
        let map = keymap(0xffea);
        assert_eq!(map.key_with(0x41), Some(38));
        assert_eq!(map.key_with(0xb2), None);
        assert_eq!(map.key_at(30), Some(38));
        assert_eq!(map.key_at(300), None);
        // A server with other key numbers.
        let other = Keymap::new(8, 1, vec![0x61; 248]);
        assert_eq!(other.key_at(30), None);
        assert!(Keymap::new(8, 0, Vec::new()).key_with(0x41).is_none());
    }

    #[test]
    fn only_layouts_with_a_third_level_use_the_right_alt_key_as_altgr() {
        assert!(keymap(ISO_LEVEL3_SHIFT).right_alt_is_altgr());
        // us: Alt_R, kr(kr104): Hangul.
        assert!(!keymap(0xffea).right_alt_is_altgr());
        assert!(!keymap(0xff31).right_alt_is_altgr());
    }

    #[test]
    fn typing_depends_on_shift_caps_lock_and_layout() {
        let map = keymap(0xffea);
        assert_eq!(map.press_for(0x61, 0, false), Some((38, false)));
        assert_eq!(map.press_for(0x41, 0, false), Some((38, true)));
        assert_eq!(map.press_for(0x61, 0, true), Some((38, true)));
        assert_eq!(map.press_for(0x41, 0, true), Some((38, false)));
        // Caps Lock does not change digits.
        assert_eq!(map.press_for(0x22, 0, true), Some((11, true)));
        // With the Cyrillic layout active, there is no key for q.
        assert_eq!(map.press_for(0x71, 0, false), Some((24, false)));
        assert_eq!(map.press_for(0x71, 1, false), None);
        assert_eq!(map.press_for(0x61, 1, false), Some((38, false)));
    }

    #[test]
    fn unused_keys_type_everything_else() {
        let mut map = keymap(0xffea);
        let hangul = |ch: char| symbol_of(ch).unwrap();
        let first = map.borrow_key(hangul('가'), &[]).unwrap();
        for layout in 0..4 {
            let press = map.press_for(hangul('가'), layout, true);
            assert_eq!(press, Some((first, false)), "layout {layout}");
        }

        // Every character gets a key of its own until none is left.
        let unused = |map: &Keymap| map.keys().any(|k| map.row(k).iter().all(|&s| s == 0));
        let mut used = vec![first];
        while unused(&map) {
            let symbol = hangul('나') + used.len() as u32;
            let key = map.borrow_key(symbol, &[]).unwrap();
            assert!(!used.contains(&key));
            used.push(key);
        }
        assert!(used.len() > 50);
        // Then the oldest one is used again, but not one that is still to be pressed.
        let second = used[1];
        assert_eq!(
            map.borrow_key(hangul('다'), &[(first, false)]),
            Some(second)
        );
        assert_eq!(map.borrow_key(hangul('라'), &[]), Some(first));
        assert_eq!(map.press_for(hangul('가'), 0, false), None);
        map.just_used(used[2]);
        assert_eq!(map.borrow_key(hangul('바'), &[]), Some(used[3]));
        let busy: Vec<Press> = used.iter().map(|&key| (key, false)).collect();
        assert_eq!(map.borrow_key(hangul('마'), &busy), None);
        assert_eq!(map.borrowed_keys().count(), used.len());

        // Another layout replaces the whole keymap, including the keys that were borrowed.
        let fresh = keymap(ISO_LEVEL3_SHIFT);
        map.update(7, fresh.symbols);
        assert_eq!(map.borrowed_keys().count(), 0);
        assert!(map.right_alt_is_altgr());
    }

    #[test]
    fn characters_have_the_symbols_of_the_x11_protocol() {
        assert_eq!(symbol_of('a'), Some(0x61));
        assert_eq!(symbol_of('é'), Some(0xe9));
        assert_eq!(symbol_of('안'), Some(0x0100_c548));
        assert_eq!(symbol_of('😀'), Some(0x0101_f600));
        assert_eq!(symbol_of('\n'), Some(0xff0d));
        assert_eq!(symbol_of('\u{1b}'), None);
    }
}
