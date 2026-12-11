//! Navi's Hotbar Keys: the key bound to each hotbar slot, drawn on the slot.
//!
//! * After the game draws the hotbar, each slot gets a small label with the key its
//!   `key.hotbar.N` binding uses, as Controls names it, shortened to fit (`M4`, `LSh`, `N7`).
//! * Settings: label every slot or only the ones whose key is not the usual 1 to 9; the top-left or
//!   top-right corner (the bottom corners belong to the item count); small, normal or automatic
//!   size.
//!
//! It only reads the player's own key bindings and draws on the HUD: no network, no files, no
//! mixins, and nothing that changes gameplay or input.

mod font;
mod keys;

use mod_api::text::TextContent;
use mod_api::{
    ClientHost, DrawContext, GuiLayerPostEvent, Hooks, Registrar, RegistrationContext, SettingSpec,
    Text,
};

use crate::keys::{ITEM, SLOTS, is_default, short_name, slot_origin, small_by_default};

const MOD_ID: &str = "navis_hotbar_keys";

/// Setting: which slots get a label.
const SETTING_SHOW: &str = "show";
/// Setting: which corner of the slot.
const SETTING_CORNER: &str = "corner";
/// Setting: label size.
const SETTING_SIZE: &str = "size";

/// Label colour, ARGB as the GUI's text and fills take it, and the darker shadow the game's own
/// text gets (a quarter of its brightness).
const WHITE: u32 = 0xFFFF_FFFF;
const SHADOW: u32 = 0xFF3F_3F3F;

/// The name of the key hotbar slot `slot` (0-based) is bound to, as the game names it: a keybind
/// component for `key.hotbar.N`, resolved by the game to the player's current binding.
fn key_name(host: &dyn ClientHost, slot: usize) -> Option<String> {
    let keybind: fn(String) -> TextContent = TextContent::Keybind;
    let text = Text::new(keybind(format!("key.hotbar.{}", slot + 1)));
    host.text_string(&text).ok()
}

/// One choice setting with its options and tooltip, all named by this mod's lang keys.
fn choice(r: &mut dyn Registrar, key: &str, options: &[&str]) {
    let _ = r.register_setting(
        SettingSpec::choice(
            key,
            format!("{MOD_ID}.setting.{key}"),
            options
                .iter()
                .map(|o| format!("{MOD_ID}.setting.{key}.{o}"))
                .collect::<Vec<_>>(),
            0,
        )
        .tooltip(format!("{MOD_ID}.setting.{key}.tooltip")),
    );
}

/// `short` in the pixel font with its top-left at `at`: a one-pixel shadow down and right, then
/// the glyphs.
fn draw_small(draw: &mut dyn DrawContext, short: &str, at: [f32; 2]) {
    for rect in font::pixels(short, [at[0] + 1.0, at[1] + 1.0]) {
        draw.fill(rect, SHADOW);
    }
    for rect in font::pixels(short, at) {
        draw.fill(rect, WHITE);
    }
}

#[derive(Default)]
struct NavisHotbarKeys;

#[mod_api::horizon_mod]
impl Hooks for NavisHotbarKeys {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        choice(r, SETTING_SHOW, &["always", "changed"]);
        choice(r, SETTING_CORNER, &["top_left", "top_right"]);
        choice(r, SETTING_SIZE, &["auto", "small", "normal"]);
        log::info!("Navi's Hotbar Keys loaded");
    }

    fn gui_layer_post(&self, host: &dyn ClientHost, event: &mut GuiLayerPostEvent<'_>) {
        if event.layer != "minecraft:hotbar" {
            return;
        }
        let only_changed = host.setting_choice(SETTING_SHOW).unwrap_or(0) == 1;
        let right = host.setting_choice(SETTING_CORNER).unwrap_or(0) == 1;
        let size = host.setting_choice(SETTING_SIZE).unwrap_or(0);
        let gui = event.draw.size();

        for slot in 0..SLOTS {
            let Some(short) = key_name(host, slot).as_deref().and_then(short_name) else {
                continue;
            };
            if only_changed && is_default(slot, &short) {
                continue;
            }
            let small = match size {
                1 => true,
                2 => false,
                _ => small_by_default(&short),
            };
            let [x, y] = slot_origin(gui, slot);
            if small {
                let short = font::fit(&short.to_ascii_uppercase());
                // One pixel in from the item square's edge, leaving room for the shadow.
                let left = if right {
                    x + ITEM - 1.0 - font::width(&short)
                } else {
                    x
                };
                draw_small(&mut *event.draw, &short, [left, y]);
            } else {
                let width = event.draw.text_width(&short);
                let left = if right { x + ITEM - width } else { x };
                event.draw.text(&short, [left, y], WHITE, true);
            }
        }
    }
}
