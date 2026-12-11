//! A tiny 3 x 5 pixel font for slot labels, drawn with plain rectangles so it is crisp at any GUI
//! scale and fits four characters across a 16-pixel item square. Original glyphs for this mod.

/// A glyph's width, in GUI pixels (its height is five rows).
pub const WIDTH: f32 = 3.0;
/// From one glyph's left edge to the next.
pub const ADVANCE: f32 = 4.0;
/// The most characters a label keeps in this font (4 x 4 - 1 = 15 pixels).
pub const MAX_CHARS: usize = 4;

/// The rows of `c` (upper-cased), top first; bit 2 is the left column, bit 0 the right.
pub fn glyph(c: char) -> [u8; 5] {
    match c.to_ascii_uppercase() {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b001, 0b001],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'J' => [0b001, 0b001, 0b001, 0b101, 0b010],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b110, 0b101, 0b101, 0b101, 0b101],
        'O' => [0b010, 0b101, 0b101, 0b101, 0b010],
        'P' => [0b110, 0b101, 0b110, 0b100, 0b100],
        'Q' => [0b010, 0b101, 0b101, 0b110, 0b011],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        ' ' => [0b000; 5],
        _ => [0b111, 0b001, 0b010, 0b000, 0b010],
    }
}

/// `text` cut to what this font keeps.
pub fn fit(text: &str) -> String {
    text.chars().take(MAX_CHARS).collect()
}

/// The width of `text` in this font, in GUI pixels.
pub fn width(text: &str) -> f32 {
    let n = text.chars().count() as f32;
    if n == 0.0 {
        0.0
    } else {
        n * ADVANCE - (ADVANCE - WIDTH)
    }
}

/// The lit pixels of `text` with its top-left at `at`, as `[x, y, 1, 1]` rectangles, each row's
/// runs merged into one rectangle.
pub fn pixels(text: &str, at: [f32; 2]) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let left = at[0] + i as f32 * ADVANCE;
        for (row, bits) in glyph(c).iter().enumerate() {
            let y = at[1] + row as f32;
            let mut col = 0;
            while col < 3 {
                if bits & (0b100 >> col) == 0 {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < 3 && bits & (0b100 >> col) != 0 {
                    col += 1;
                }
                out.push([left + start as f32, y, (col - start) as f32, 1.0]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_characters_fit_a_slot() {
        assert_eq!(width("RCTL"), 15.0);
        assert_eq!(width("1"), 3.0);
        assert_eq!(width(""), 0.0);
        assert_eq!(fit("SPACE"), "SPAC");
    }

    #[test]
    fn rows_merge_into_runs() {
        // "7": a full top row, then the right column.
        let px = pixels("7", [10.0, 20.0]);
        assert_eq!(px[0], [10.0, 20.0, 3.0, 1.0]);
        assert_eq!(px[1], [12.0, 21.0, 1.0, 1.0]);
        assert_eq!(px.len(), 5);
    }

    #[test]
    fn every_glyph_fits_three_columns() {
        for c in "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. ?".chars() {
            assert!(glyph(c).iter().all(|row| *row < 0b1000), "{c}");
        }
    }
}
