//! The dock with the keyboard: where each key goes. Windows' own taskbar has the same ones after
//! Win+T: arrows, Home and End, Enter, the menu key and Escape. Tab goes from group to group.

/// The shortcuts to choose from that bring everything out and give the keyboard to the dock, with
/// the number of the key in Windows. All with Ctrl and Alt. The first is none, and the second is
/// what it is at first: with it no keyboard writes a sign, as many do with Ctrl, Alt and a letter.
pub const REVEALS: [(&str, u32); 5] = [("", 0), ("Ctrl+Alt+Home", 0x24), ("Ctrl+Alt+Space", 0x20), ("Ctrl+Alt+D", 0x44), ("Ctrl+Alt+B", 0x42)];

pub fn reveal_key(name: &str) -> u32 {
    REVEALS.iter().find(|r| r.0 == name).map_or(0, |r| r.1)
}

/// Something one can stop at, in the order it lies on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub strip: usize,
    pub group: usize,
    pub item: usize,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Next,
    Back,
    NextGroup,
    GroupBack,
    First,
    Last,
    Letter(char),
    Press,
    Menu,
    Leave,
}

/// What a key means. `turned`: the strip runs from right to left.
pub fn read(vk: u16, shift: bool, turned: bool) -> Option<Key> {
    Some(match vk {
        0x25 if turned => Key::Next,
        0x27 if turned => Key::Back,
        0x25 | 0x26 => Key::Back,
        0x27 | 0x28 => Key::Next,
        0x09 if shift => Key::GroupBack,
        0x09 => Key::NextGroup,
        0x24 => Key::First,
        0x23 => Key::Last,
        0x0d | 0x20 => Key::Press,
        0x5d => Key::Menu,
        0x79 if shift => Key::Menu,
        0x1b => Key::Leave,
        0x30..=0x39 | 0x41..=0x5a => Key::Letter(vk as u8 as char),
        _ => return None,
    })
}

/// Where a key leads from `now`. It goes round at both ends.
pub fn go(stops: &[Stop], now: Option<usize>, key: Key) -> Option<usize> {
    let n = stops.len();
    if n == 0 {
        return None;
    }
    let Some(now) = now.filter(|i| *i < n) else { return Some(0) };
    let group = |i: usize| (stops[i].strip, stops[i].group);
    let first_of = |i: usize| stops.iter().position(|s| (s.strip, s.group) == group(i)).unwrap_or(i);
    Some(match key {
        Key::Next => (now + 1) % n,
        Key::Back => (now + n - 1) % n,
        Key::First => 0,
        Key::Last => n - 1,
        Key::NextGroup => (now..n).find(|i| group(*i) != group(now)).unwrap_or(0),
        Key::GroupBack => first_of((first_of(now) + n - 1) % n),
        // The next one that begins with it, as in a list.
        Key::Letter(c) => (1..=n).map(|by| (now + by) % n).find(|i| stops[*i].name.chars().next().is_some_and(|f| f.to_uppercase().eq(c.to_uppercase()))).unwrap_or(now),
        Key::Press | Key::Menu | Key::Leave => now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stops() -> Vec<Stop> {
        [(0, 0, "Start"), (0, 0, "Mail"), (0, 0, "Maps"), (0, 1, "Volume 40%"), (1, 0, "Clock")].iter().enumerate().map(|(item, s)| Stop { strip: s.0, group: s.1, item, name: s.2.into() }).collect()
    }

    #[test]
    fn keys_go_along_and_round() {
        let s = stops();
        let to = |now, key| go(&s, Some(now), key).unwrap();
        assert_eq!([to(0, Key::Next), to(4, Key::Next), to(0, Key::Back), to(2, Key::First), to(2, Key::Last)], [1, 0, 4, 0, 4]);
        assert_eq!([to(1, Key::NextGroup), to(3, Key::NextGroup), to(4, Key::NextGroup)], [3, 4, 0]);
        assert_eq!([to(4, Key::GroupBack), to(3, Key::GroupBack), to(1, Key::GroupBack)], [3, 0, 4]);
        assert_eq!([to(0, Key::Letter('M')), to(1, Key::Letter('M')), to(2, Key::Letter('M')), to(0, Key::Letter('X'))], [1, 2, 1, 0]);
        assert_eq!((go(&s, None, Key::Next), go(&s, Some(9), Key::Next), go(&[], Some(0), Key::Next)), (Some(0), Some(0), None));
    }

    #[test]
    fn arrows_follow_the_reading_direction() {
        assert_eq!((read(0x25, false, false), read(0x25, false, true)), (Some(Key::Back), Some(Key::Next)));
        assert_eq!((read(0x28, false, true), read(0x09, true, false)), (Some(Key::Next), Some(Key::GroupBack)));
        assert_eq!((read(0x79, true, false), read(0x79, false, false), read(0x10, true, false)), (Some(Key::Menu), None, None));
    }

    #[test]
    fn there_may_be_no_shortcut_and_none_is_the_emergency_one() {
        assert_eq!((reveal_key(""), reveal_key("Ctrl+Alt+D"), reveal_key("Ctrl+C")), (0, 0x44, 0));
        assert!(REVEALS.iter().all(|r| !r.0.contains("Shift")));
    }
}