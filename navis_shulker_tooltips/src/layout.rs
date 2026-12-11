//! Pure layout maths for the preview panel, kept apart so it can be unit-tested.

/// One inventory slot, in GUI pixels.
pub const SLOT: f32 = 18.0;
/// Slots per row.
pub const COLUMNS: usize = 9;
/// Inset between the panel's edge and its slots, as in a vanilla container screen.
pub const PAD: f32 = 7.0;
/// Space kept under the panel before the next tooltip line.
pub const GAP_BELOW: f32 = 3.0;

/// A grid of `columns` x `rows` slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
}

impl Grid {
    /// A container's real layout: nine wide, as many rows as `capacity` needs (at least one).
    pub fn slots(capacity: usize) -> Self {
        Self {
            columns: COLUMNS,
            rows: capacity.div_ceil(COLUMNS).max(1),
        }
    }

    /// `kinds` merged entries: one row as wide as needed, then full rows of nine.
    pub fn compact(kinds: usize) -> Self {
        let kinds = kinds.max(1);
        Self {
            columns: kinds.min(COLUMNS),
            rows: kinds.div_ceil(COLUMNS),
        }
    }

    pub fn cells(&self) -> usize {
        self.columns * self.rows
    }

    /// The panel's `[width, height]` in GUI pixels, padding included.
    pub fn panel_size(&self) -> [f32; 2] {
        [
            self.columns as f32 * SLOT + PAD * 2.0,
            self.rows as f32 * SLOT + PAD * 2.0,
        ]
    }

    /// Top-left of `cell` (row-major) for a panel whose top-left is `origin`.
    pub fn cell_origin(&self, cell: usize, origin: [f32; 2]) -> [f32; 2] {
        let column = cell % self.columns;
        let row = cell / self.columns;
        [
            origin[0] + PAD + column as f32 * SLOT,
            origin[1] + PAD + row as f32 * SLOT,
        ]
    }
}

/// The count drawn on a merged entry: `None` for 1 (the game draws none), the number up to 999,
/// then `1.2k` style (one decimal under 10k, whole thousands above).
pub fn compact_label(total: u64) -> Option<String> {
    match total {
        0 | 1 => None,
        2..=999 => Some(total.to_string()),
        1_000..=9_999 => {
            let tenths = total / 100;
            if tenths.is_multiple_of(10) {
                Some(format!("{}k", tenths / 10))
            } else {
                Some(format!("{}.{}k", tenths / 10, tenths % 10))
            }
        }
        _ => Some(format!("{}k", total / 1_000)),
    }
}

/// An opaque grey level `gray` multiplied by `tint` (`0xRRGGBB`), as `0xFFRRGGBB`: how a
/// vanilla-grey panel is coloured by a dye.
pub fn mul(gray: u32, tint: u32) -> u32 {
    let channel = |shift: u32| (gray.min(0xFF) * ((tint >> shift) & 0xFF)) / 0xFF;
    0xFF00_0000 | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// `tint` moved `percent`% of the way to white, so dark dyes still leave a readable panel.
pub fn lighten(tint: u32, percent: u32) -> u32 {
    let percent = percent.min(100);
    let channel = |shift: u32| {
        let c = (tint >> shift) & 0xFF;
        c + (0xFF - c) * percent / 100
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Java's `String.format` for `%s` and `%N$s` only, as Minecraft translations use them.
pub fn java_format(pattern: &str, args: &[String]) -> String {
    let mut out = String::new();
    let mut next = 0;
    let mut rest = pattern;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(tail) = after.strip_prefix('s') {
            out.push_str(args.get(next).map_or("", String::as_str));
            next += 1;
            rest = tail;
        } else if let Some(tail) = after.strip_prefix('%') {
            out.push('%');
            rest = tail;
        } else if let Some(dollar) = after.find("$s")
            && let Ok(n) = after[..dollar].parse::<usize>()
        {
            out.push_str(args.get(n.wrapping_sub(1)).map_or("", String::as_str));
            rest = &after[dollar + 2..];
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shulker_box_is_three_rows_of_nine() {
        let grid = Grid::slots(27);
        assert_eq!((grid.columns, grid.rows), (9, 3));
        assert_eq!(grid.panel_size(), [176.0, 68.0]);
    }

    #[test]
    fn compact_grid_shrinks_to_its_entries() {
        assert_eq!(
            Grid::compact(3),
            Grid {
                columns: 3,
                rows: 1
            }
        );
        assert_eq!(
            Grid::compact(9),
            Grid {
                columns: 9,
                rows: 1
            }
        );
        assert_eq!(
            Grid::compact(10),
            Grid {
                columns: 9,
                rows: 2
            }
        );
        assert_eq!(
            Grid::compact(27),
            Grid {
                columns: 9,
                rows: 3
            }
        );
    }

    #[test]
    fn cells_are_row_major() {
        let grid = Grid::slots(27);
        assert_eq!(grid.cell_origin(0, [10.0, 20.0]), [17.0, 27.0]);
        assert_eq!(grid.cell_origin(10, [0.0, 0.0]), [25.0, 25.0]);
    }

    #[test]
    fn labels_stay_short() {
        assert_eq!(compact_label(1), None);
        assert_eq!(compact_label(64), Some("64".into()));
        assert_eq!(compact_label(999), Some("999".into()));
        assert_eq!(compact_label(1_000), Some("1k".into()));
        assert_eq!(compact_label(1_728), Some("1.7k".into()));
        assert_eq!(compact_label(27 * 64 * 64), Some("110k".into()));
    }

    #[test]
    fn mul_tints_a_grey() {
        assert_eq!(mul(0xC6, 0xFF_FFFF), 0xFFC6_C6C6);
        assert_eq!(mul(0xFF, 0xFF_8000), 0xFFFF_8000);
        assert_eq!(mul(0x80, 0x00_00FF), 0xFF00_0080);
    }

    #[test]
    fn lighten_moves_towards_white() {
        assert_eq!(lighten(0x00_0000, 50), 0x7F_7F7F);
        assert_eq!(lighten(0x12_3456, 0), 0x12_3456);
        assert_eq!(lighten(0x12_3456, 100), 0xFF_FFFF);
    }

    #[test]
    fn java_format_fills_plain_and_numbered_args() {
        let args = ["64".to_string(), "Oak Log".to_string()];
        assert_eq!(java_format("%s x %s", &args), "64 x Oak Log");
        assert_eq!(java_format("%2$s× %1$s", &args), "Oak Log× 64");
        assert_eq!(
            java_format("and %s more...", &["3".to_string()]),
            "and 3 more..."
        );
        assert_eq!(java_format("100%%", &[]), "100%");
    }
}
