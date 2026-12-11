//! Pure layout maths for the preview panel, kept apart so it can be unit-tested.

/// One inventory slot, in GUI pixels.
pub const SLOT: f32 = 18.0;
/// Slots per row.
pub const COLUMNS: usize = 9;
/// Padding between the panel's edge and its slots.
pub const PAD: f32 = 2.0;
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

/// Container sizes that are not a shulker box: whole rows of nine, at least three.
pub fn round_up_rows(slots: usize) -> usize {
    slots.div_ceil(COLUMNS).max(3) * COLUMNS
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

/// `tint` (`0xRRGGBB`) scaled to `level`/255 brightness, with alpha `alpha`, as `0xAARRGGBB`.
pub fn shade(tint: u32, level: u32, alpha: u32) -> u32 {
    let channel = |shift: u32| ((tint >> shift) & 0xFF) * level / 0xFF;
    (alpha.min(0xFF) << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shulker_box_is_three_rows_of_nine() {
        let grid = Grid::slots(27);
        assert_eq!((grid.columns, grid.rows), (9, 3));
        assert_eq!(grid.panel_size(), [9.0 * 18.0 + 4.0, 3.0 * 18.0 + 4.0]);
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
        assert_eq!(grid.cell_origin(0, [10.0, 20.0]), [12.0, 22.0]);
        assert_eq!(grid.cell_origin(10, [0.0, 0.0]), [2.0 + 18.0, 2.0 + 18.0]);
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
    fn other_containers_round_to_rows() {
        assert_eq!(round_up_rows(5), 27);
        assert_eq!(round_up_rows(30), 36);
    }

    #[test]
    fn shade_scales_each_channel() {
        assert_eq!(shade(0xFF_8000, 0x80, 0xFF), 0xFF80_4000);
        assert_eq!(shade(0xFF_FFFF, 0xFF, 0x40), 0x40FF_FFFF);
    }
}
