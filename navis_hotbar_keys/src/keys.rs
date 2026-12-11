//! Pure helpers, kept apart so they can be unit-tested: short key names and hotbar positions.

/// Hotbar slots.
pub const SLOTS: usize = 9;
/// An item's square in a hotbar slot, in GUI pixels.
pub const ITEM: f32 = 16.0;

/// Top-left of hotbar slot `slot`'s item square on a GUI `size` wide and high, where the game
/// draws the hotbar: centred, 182 pixels wide, its bottom on the screen's.
pub fn slot_origin(size: [f32; 2], slot: usize) -> [f32; 2] {
    let centre = (size[0] / 2.0).floor();
    [centre - 88.0 + 20.0 * slot as f32, size[1] - 19.0]
}

/// A key's name as Controls shows it, shortened to fit in a corner of a slot: one character
/// stays as it is, mouse buttons become `LMB`/`RMB`/`MMB`/`M4` (from `Button 4`), left and right modifiers `LShift`
/// style become `LSh`, keypad keys `N1`, and anything else its first few letters. `None` for an
/// unbound key or an empty name.
pub fn short_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("Not Bound") {
        return None;
    }
    if name.chars().count() == 1 {
        return Some(name.to_uppercase());
    }
    let lower = name.to_ascii_lowercase();
    let short = match lower.as_str() {
        "left button" => "LMB".to_string(),
        "right button" => "RMB".to_string(),
        "middle button" => "MMB".to_string(),
        "space" => "Spc".to_string(),
        "tab" => "Tab".to_string(),
        "enter" => "Ent".to_string(),
        "backspace" => "Bks".to_string(),
        "caps lock" => "Cap".to_string(),
        "escape" => "Esc".to_string(),
        "insert" => "Ins".to_string(),
        "delete" => "Del".to_string(),
        "home" => "Hom".to_string(),
        "end" => "End".to_string(),
        "page up" => "PgU".to_string(),
        "page down" => "PgD".to_string(),
        "up arrow" | "up" => "Up".to_string(),
        "down arrow" | "down" => "Dn".to_string(),
        "left arrow" | "left" => "Lt".to_string(),
        "right arrow" | "right" => "Rt".to_string(),
        _ => {
            if let Some(n) = lower
                .strip_prefix("mouse button ")
                .or_else(|| lower.strip_prefix("button "))
            {
                format!("M{n}")
            } else if let Some(rest) = lower.strip_prefix("keypad ") {
                format!("N{}", rest.trim().to_uppercase())
            } else if let Some(rest) = side_key(&lower, "left ") {
                format!("L{rest}")
            } else if let Some(rest) = side_key(&lower, "right ") {
                format!("R{rest}")
            } else if lower.starts_with('f') && lower[1..].parse::<u8>().is_ok() {
                name.to_uppercase()
            } else {
                let mut letters = name.chars().filter(|c| !c.is_whitespace());
                let first: String = letters
                    .next()
                    .map(|c| c.to_uppercase().collect())
                    .unwrap_or_default();
                first + &letters.take(2).collect::<String>()
            }
        }
    };
    Some(short)
}

/// `Left Shift` -> `Sh`, `Right Control` -> `Ctl`: a modifier key named with its side.
fn side_key(lower: &str, side: &str) -> Option<&'static str> {
    match lower.strip_prefix(side)? {
        "shift" => Some("Sh"),
        "control" | "ctrl" => Some("Ctl"),
        "alt" => Some("Alt"),
        "win" | "super" | "command" | "cmd" | "meta" => Some("Win"),
        _ => None,
    }
}

/// Whether slot `slot` (0-based) still has its usual key, `1` to `9`.
pub fn is_default(slot: usize, short: &str) -> bool {
    short == (slot + 1).to_string()
}

/// Whether the automatic size uses the small pixel font: past two characters the game's text
/// would spill out of the slot.
pub fn small_by_default(short: &str) -> bool {
    short.chars().count() > 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotbar_slots_sit_where_the_game_draws_them() {
        assert_eq!(slot_origin([480.0, 270.0], 0), [152.0, 251.0]);
        assert_eq!(slot_origin([480.0, 270.0], 8), [312.0, 251.0]);
        // An odd width rounds the centre down, as the game's integer maths does.
        assert_eq!(slot_origin([481.0, 270.0], 0), [152.0, 251.0]);
    }

    #[test]
    fn short_names_fit_a_slot() {
        assert_eq!(short_name("1").as_deref(), Some("1"));
        assert_eq!(short_name("q").as_deref(), Some("Q"));
        assert_eq!(short_name("Mouse Button 4").as_deref(), Some("M4"));
        // The game's own name for an extra mouse button.
        assert_eq!(short_name("Button 4").as_deref(), Some("M4"));
        assert_eq!(short_name("Left Button").as_deref(), Some("LMB"));
        assert_eq!(short_name("Left Shift").as_deref(), Some("LSh"));
        assert_eq!(short_name("Right Control").as_deref(), Some("RCtl"));
        assert_eq!(short_name("Keypad 7").as_deref(), Some("N7"));
        assert_eq!(short_name("F5").as_deref(), Some("F5"));
        assert_eq!(short_name("Space").as_deref(), Some("Spc"));
        assert_eq!(short_name("Grave Accent").as_deref(), Some("Gra"));
        assert_eq!(short_name("Not Bound"), None);
        assert_eq!(short_name("  "), None);
    }

    #[test]
    fn default_keys_are_the_digits() {
        assert!(is_default(0, "1"));
        assert!(is_default(8, "9"));
        assert!(!is_default(0, "M4"));
        assert!(!is_default(1, "1"));
    }

    #[test]
    fn long_labels_shrink() {
        assert!(!small_by_default("1"));
        assert!(!small_by_default("M4"));
        assert!(small_by_default("LSh"));
    }
}
