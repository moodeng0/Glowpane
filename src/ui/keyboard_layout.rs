//! Where every key sits in the keyboard picture, row by row from the top.

use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK, MapVirtualKeyW};

pub struct KeySpot {
    /// 1 is a normal letter key.
    pub width: f32,
    /// Its scan code, or `None` for an empty space.
    pub place: Option<i32>,
    pub label: String,
    pub rows: f32,
}

pub type Rows = [Vec<KeySpot>; 6];

pub struct Layout {
    pub main: Rows,
    pub arrows: Rows,
    pub numbers: Rows,
}

fn key(width: f32, place: i32, label: &str) -> KeySpot {
    KeySpot { width, place: Some(place), label: label.to_string(), rows: 1.0 }
}

fn tall(place: i32, label: &str) -> KeySpot {
    KeySpot { rows: 2.0, ..key(1.0, place, label) }
}

fn gap(width: f32) -> KeySpot {
    KeySpot { width, place: None, label: String::new(), rows: 1.0 }
}

fn letter(place: i32, width: f32) -> KeySpot {
    key(width, place, &printed_on(place))
}

// A row of letters, with a wider key at each end.
fn row(start: KeySpot, first: i32, count: i32, end: KeySpot) -> Vec<KeySpot> {
    std::iter::once(start).chain((first..first + count).map(|place| letter(place, 1.0))).chain([end]).collect()
}

fn small_keys(keys: &[(i32, &str)]) -> Vec<KeySpot> {
    keys.iter().map(|(place, label)| key(1.0, *place, label)).collect()
}

// Asks Windows what this key types, so a French or German keyboard shows its own letters.
fn printed_on(place: i32) -> String {
    let code = unsafe { MapVirtualKeyW(MapVirtualKeyW(place as u32, MAPVK_VSC_TO_VK), MAPVK_VK_TO_CHAR) } & 0x7FFF;
    char::from_u32(code).filter(|c| *c > ' ').map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

impl Layout {
    pub fn new() -> Layout {
        let mut top = vec![key(1.0, 0x01, "Esc"), gap(1.0)];
        for (i, place) in [0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x57, 0x58].into_iter().enumerate() {
            if i == 4 || i == 8 {
                top.push(gap(0.5));
            }
            top.push(key(1.0, place, &format!("F{}", i + 1)));
        }
        Layout {
            main: [
                top,
                row(letter(0x29, 1.0), 0x02, 12, key(2.0, 0x0E, "Back")),
                row(key(1.5, 0x0F, "Tab"), 0x10, 12, letter(0x2B, 1.5)),
                row(key(1.75, 0x3A, "Caps"), 0x1E, 11, key(2.25, 0x1C, "Enter")),
                row(key(2.25, 0x2A, "Shift"), 0x2C, 10, key(2.75, 0x36, "Shift")),
                vec![
                    key(1.25, 0x1D, "Ctrl"),
                    key(1.25, 0xE05B, "Win"),
                    key(1.25, 0x38, "Alt"),
                    key(6.25, 0x39, ""),
                    key(1.25, 0xE038, "Alt"),
                    key(1.25, 0xE05C, "Fn"),
                    key(1.25, 0xE05D, "Menu"),
                    key(1.25, 0xE01D, "Ctrl"),
                ],
            ],
            arrows: [
                small_keys(&[(0xE037, "Prt"), (0x46, "Scr"), (0x45, "Pse")]),
                small_keys(&[(0xE052, "Ins"), (0xE047, "Home"), (0xE049, "PgUp")]),
                small_keys(&[(0xE053, "Del"), (0xE04F, "End"), (0xE051, "PgDn")]),
                vec![],
                vec![gap(1.0), key(1.0, 0xE048, "\u{2191}")],
                small_keys(&[(0xE04B, "\u{2190}"), (0xE050, "\u{2193}"), (0xE04D, "\u{2192}")]),
            ],
            numbers: [
                vec![],
                small_keys(&[(0xE045, "Num"), (0xE035, "/"), (0x37, "*"), (0x4A, "-")]),
                vec![key(1.0, 0x47, "7"), key(1.0, 0x48, "8"), key(1.0, 0x49, "9"), tall(0x4E, "+")],
                small_keys(&[(0x4B, "4"), (0x4C, "5"), (0x4D, "6")]),
                vec![key(1.0, 0x4F, "1"), key(1.0, 0x50, "2"), key(1.0, 0x51, "3"), tall(0xE01C, "Ent")],
                vec![key(2.0, 0x52, "0"), key(1.0, 0x53, ".")],
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_line_up_and_no_key_is_used_twice() {
        let layout = Layout::new();
        for row in &layout.main {
            assert_eq!(row.iter().map(|k| k.width).sum::<f32>(), 15.0);
        }
        let places: Vec<_> = [&layout.main, &layout.arrows, &layout.numbers].into_iter().flatten().flatten().filter_map(|k| k.place).collect();
        let different: std::collections::HashSet<_> = places.iter().collect();
        assert_eq!(places.len(), different.len());
        assert!(places.len() >= 104);
    }
}
