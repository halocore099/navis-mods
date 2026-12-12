//! Player faces. A player loaded near you is drawn by the game as it shows them in the world
//! (their real skin, and their helmet if they wear one), facing the viewer and cut off to the
//! face. Anyone else gets a plain face: the game build this targets gives a mod no other way
//! to a player's skin, and the mod downloads nothing.

use mod_api::{ClientHost, DrawContext, GuiEntity, GuiEntityLook, GuiEntityView};

use crate::buf::Uuid;

/// A face is drawn this many GUI pixels square.
pub const SIZE: f32 = 12.0;

/// The setting that turns real faces on (off: plain faces only).
pub const S_FACES: &str = "faces";

/// A player's head is half a block wide; standing, its middle is 1.75 blocks above their feet,
/// 0.85 above the middle of their 1.8-block box, which the game centres in the view.
const HEAD_BLOCKS: f32 = 0.5;
const HEAD_ABOVE_MIDDLE: f32 = 0.85;

/// Draw `uuid`'s face with its top-left corner at `at`.
pub fn draw(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    uuid: Uuid,
    _name: &str,
    at: [f32; 2],
) {
    if host.setting_bool(S_FACES).unwrap_or(true)
        && let Some(player) = crate::nearby_entity(uuid)
    {
        let view = GuiEntityView::new(
            [at[0], at[1], at[0] + SIZE, at[1] + SIZE],
            SIZE / HEAD_BLOCKS,
            HEAD_ABOVE_MIDDLE,
            GuiEntityLook::Turned {
                yaw: 0.0,
                pitch: 0.0,
            },
        );
        let entity = GuiEntity::existing(player);
        if draw.entity(&entity, view).is_ok() {
            return;
        }
    }
    placeholder(draw, at);
}

/// A plain face: original pixel art, drawn with fills.
fn placeholder(draw: &mut dyn DrawContext, [x, y]: [f32; 2]) {
    let px = SIZE / 8.0;
    draw.fill([x, y, SIZE, SIZE], 0xFF6E_6E74);
    draw.fill([x, y, SIZE, 2.0 * px], 0xFF4A_4A50);
    draw.fill([x + px, y + 4.0 * px, px * 2.0, px], 0xFF2A_2A30);
    draw.fill([x + 5.0 * px, y + 4.0 * px, px * 2.0, px], 0xFF2A_2A30);
}
