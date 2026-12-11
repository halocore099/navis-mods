//! Navi's Shulker Tooltips: see what a shulker box holds right in its tooltip.
//!
//! * **Always on, no key needed.** Hovering a filled shulker box shows a preview inside the normal
//!   tooltip, laid out by the game with every other line, so it never covers the tooltip or flickers.
//! * **Compact view** (default) merges identical stacks and sorts them by amount, so a box of 27
//!   stacks of cobblestone reads as one icon marked `1.7k`. **Hold Shift** for the box's real slot
//!   layout. A setting swaps the two, or shows the preview only while Shift is held.
//! * **Tinted** in the box's own dye colour, with a `slots used · items` line under it.
//! * Vanilla's short "Item x64 / and N more..." list is replaced by the preview (a setting keeps it).
//!
//! Everything is read from the stack's own `minecraft:container` component on the client: no
//! network traffic, no files, no mixins. It uses the portable mod API only, so the same source
//! builds as a sandboxed WebAssembly `.hmod`.

mod layout;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use mod_api::text::TextContent;
use mod_api::{
    ClientHost, DrawContext, Flow, Hooks, ItemKey, ItemPart, ItemStack, Registrar,
    RegistrationContext, RenderTooltipGatherComponentsEvent, SettingSpec, Tag, Text,
    TooltipComponentDrawEvent, TooltipElement, TooltipImage, TooltipImageSource,
};

use crate::layout::{Grid, SLOT, compact_label};

const MOD_ID: &str = "navis_shulker_tooltips";

/// Setting: which view the preview shows.
const SETTING_VIEW: &str = "view";
/// Setting: keep vanilla's own text list of the contents.
const SETTING_VANILLA_LIST: &str = "vanilla_list";

/// Slots in a shulker box.
const SHULKER_SLOTS: usize = 27;

/// Tooltip line colours, packed `0xRRGGBBAA` as `TooltipElement::Text` takes them.
const LINE_GRAY: u32 = 0xAAAA_AAFF;
const LINE_DARK_GRAY: u32 = 0x5555_55FF;

/// Undyed shulker box tint, `0xRRGGBB`.
const PLAIN_TINT: u32 = 0x8E_6A9A;

/// The sixteen dyes and the tint this mod gives each one's box (`0xRRGGBB`, picked by eye).
const DYE_TINTS: [(&str, u32); 16] = [
    ("white", 0xE6_E6E2),
    ("orange", 0xE0_7A28),
    ("magenta", 0xB8_50B0),
    ("light_blue", 0x4A_A6D0),
    ("yellow", 0xE8_C43A),
    ("lime", 0x7C_B82C),
    ("pink", 0xE0_8CA8),
    ("gray", 0x50_5458),
    ("light_gray", 0x96_9692),
    ("cyan", 0x24_8C88),
    ("purple", 0x80_40AC),
    ("blue", 0x40_4CA0),
    ("brown", 0x7A_5236),
    ("green", 0x5A_7624),
    ("red", 0xA4_3430),
    ("black", 0x2A_2A2E),
];

/// Shulker box item -> panel tint, filled at registration.
static TINTS: OnceLock<HashMap<ItemKey, u32>> = OnceLock::new();

/// Whether the preview gathered for the current tooltip is the full slot grid (else compact).
/// Gather and draw run in the same frame; this carries the choice from one to the other.
static SHOWING_FULL: AtomicBool = AtomicBool::new(false);

/// What a box holds: each filled slot and the stack in it.
struct Contents {
    slots: Vec<(usize, ItemStack)>,
    /// How many slots the container has (27 for a shulker box).
    capacity: usize,
}

impl Contents {
    fn items(&self) -> u64 {
        self.slots.iter().map(|(_, s)| u64::from(s.count())).sum()
    }

    /// Identical stacks merged, the largest amount first (ties keep slot order).
    fn merged(&self) -> Vec<(ItemStack, u64)> {
        let mut out: Vec<(ItemStack, u64)> = Vec::new();
        for (_, stack) in &self.slots {
            match out.iter_mut().find(|(s, _)| s.is_stackable_with(stack)) {
                Some((_, total)) => *total += u64::from(stack.count()),
                None => out.push((stack.clone(), u64::from(stack.count()))),
            }
        }
        out.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        out
    }

    fn full_grid(&self) -> Grid {
        Grid::slots(self.capacity)
    }

    fn compact_grid(&self) -> Grid {
        Grid::compact(self.merged().len())
    }
}

/// Reads the `minecraft:container` component of a stack. `None` when it has none or it is empty.
fn contents_of(host: &dyn ClientHost, stack: &ItemStack) -> Option<Contents> {
    let root = Tag::Compound(stack.components()?.as_nbt().clone());
    let Some(Tag::List(entries)) = root.get("minecraft:container") else {
        return None;
    };
    let mut slots = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let slot = entry
            .get("slot")
            .and_then(int_of)
            .and_then(|s| usize::try_from(s).ok())
            .unwrap_or(index);
        let Some(Tag::Compound(item)) = entry.get("item") else {
            continue;
        };
        if let Some(stack) = ItemStack::from_nbt(host, item) {
            slots.push((slot, stack));
        }
    }
    if slots.is_empty() {
        return None;
    }
    let highest = slots.iter().map(|(s, _)| *s).max().unwrap_or(0);
    let capacity = if is_shulker(stack) {
        SHULKER_SLOTS.max(highest + 1)
    } else {
        layout::round_up_rows(highest + 1)
    };
    Some(Contents { slots, capacity })
}

fn int_of(tag: &Tag) -> Option<i32> {
    match tag {
        Tag::Int(v) => Some(*v),
        Tag::Short(v) => Some(i32::from(*v)),
        Tag::Byte(v) => Some(i32::from(*v)),
        _ => None,
    }
}

fn is_shulker(stack: &ItemStack) -> bool {
    TINTS.get().is_some_and(|t| t.contains_key(&stack.item()))
}

fn tint_of(stack: &ItemStack) -> u32 {
    TINTS
        .get()
        .and_then(|t| t.get(&stack.item()).copied())
        .unwrap_or(PLAIN_TINT)
}

fn shift_held(host: &dyn ClientHost) -> bool {
    host.modifiers().shift()
        || host.is_key_down("key.keyboard.left.shift")
        || host.is_key_down("key.keyboard.right.shift")
}

/// Which view to show now, or `None` for no preview.
fn view_now(host: &dyn ClientHost) -> Option<bool> {
    let shift = shift_held(host);
    match host.setting_choice(SETTING_VIEW).unwrap_or(0) {
        // Compact; Shift for the slots.
        0 => Some(shift),
        // Slots; Shift for compact.
        1 => Some(!shift),
        // Only while Shift is held, as slots.
        _ => shift.then_some(true),
    }
}

/// A translated line with `{name}` placeholders filled, English when the key is missing.
fn tr(host: &dyn ClientHost, key: &str, english: &str, args: &[(&str, String)]) -> String {
    let mut line = host
        .translate(&format!("{MOD_ID}.{key}"))
        .unwrap_or_else(|| english.to_string());
    for (name, value) in args {
        line = line.replace(&format!("{{{name}}}"), value);
    }
    line
}

/// Whether a tooltip element is vanilla's text list of a container's contents.
fn is_vanilla_contents_line(element: &TooltipElement) -> bool {
    let TooltipElement::Text(text, _) = element else {
        return false;
    };
    matches!(
        &text.content,
        TextContent::Translatable { key, .. }
            if key == "item.container.item_count" || key == "item.container.more_items"
    )
}

/// Draws one inset slot, 18 x 18, in the panel's tint.
fn draw_slot(draw: &mut dyn DrawContext, x: f32, y: f32, tint: u32) {
    draw.fill([x, y, SLOT, SLOT], layout::shade(tint, 0x30, 0xC0));
    draw.fill([x, y, SLOT, 1.0], layout::shade(tint, 0x10, 0xE0));
    draw.fill([x, y, 1.0, SLOT], layout::shade(tint, 0x10, 0xE0));
}

#[derive(Default)]
struct ShulkerPreview;

#[mod_api::horizon_part]
impl ItemPart for ShulkerPreview {
    /// The preview `render_tooltip_gather_components` put into the tooltip.
    fn tooltip_component_draw(
        &self,
        host: &dyn ClientHost,
        event: &mut TooltipComponentDrawEvent<'_>,
    ) {
        let Some(contents) = contents_of(host, event.stack) else {
            return;
        };
        let full = SHOWING_FULL.load(Ordering::Relaxed);
        let tint = tint_of(event.stack);
        let [ox, oy] = event.origin;
        let draw = &mut *event.draw;

        let grid = if full {
            contents.full_grid()
        } else {
            contents.compact_grid()
        };
        let [w, h] = grid.panel_size();
        draw.fill([ox, oy, w, h], layout::shade(tint, 0x60, 0x90));

        if full {
            for cell in 0..grid.cells() {
                let [x, y] = grid.cell_origin(cell, [ox, oy]);
                draw_slot(draw, x, y, tint);
            }
            for (slot, stack) in &contents.slots {
                if *slot < grid.cells() {
                    let [x, y] = grid.cell_origin(*slot, [ox, oy]);
                    draw.gui_draw_item_with(stack, [x + 1.0, y + 1.0], None);
                }
            }
        } else {
            for (cell, (stack, total)) in contents.merged().iter().enumerate() {
                let [x, y] = grid.cell_origin(cell, [ox, oy]);
                draw_slot(draw, x, y, tint);
                let label = compact_label(*total);
                draw.gui_draw_item_with(stack, [x + 1.0, y + 1.0], label.as_deref());
            }
        }
    }
}

#[derive(Default)]
struct NavisShulkerTooltips;

#[mod_api::horizon_mod]
impl Hooks for NavisShulkerTooltips {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let _ = r.register_setting(
            SettingSpec::choice(
                SETTING_VIEW,
                format!("{MOD_ID}.setting.view"),
                [
                    format!("{MOD_ID}.setting.view.compact"),
                    format!("{MOD_ID}.setting.view.slots"),
                    format!("{MOD_ID}.setting.view.shift_only"),
                ],
                0,
            )
            .tooltip(format!("{MOD_ID}.setting.view.tooltip")),
        );
        let _ = r.register_setting(
            SettingSpec::choice(
                SETTING_VANILLA_LIST,
                format!("{MOD_ID}.setting.vanilla_list"),
                [
                    format!("{MOD_ID}.setting.vanilla_list.hide"),
                    format!("{MOD_ID}.setting.vanilla_list.keep"),
                ],
                0,
            )
            .tooltip(format!("{MOD_ID}.setting.vanilla_list.tooltip")),
        );

        let mut tints = HashMap::new();
        let plain = r.item_key("minecraft:shulker_box");
        tints.insert(plain, PLAIN_TINT);
        r.item_part(plain, ShulkerPreview);
        for (dye, tint) in DYE_TINTS {
            let key = r.item_key(&format!("minecraft:{dye}_shulker_box"));
            tints.insert(key, tint);
            r.item_part(key, ShulkerPreview);
        }
        let _ = TINTS.set(tints);
    }

    fn render_tooltip_gather_components(
        &self,
        host: &dyn ClientHost,
        event: &mut RenderTooltipGatherComponentsEvent<'_>,
    ) -> Flow {
        if !is_shulker(event.stack) {
            return Flow::Continue;
        }
        let Some(contents) = contents_of(host, event.stack) else {
            return Flow::Continue;
        };
        let Some(full) = view_now(host) else {
            event.elements.push(TooltipElement::Text(
                Text::literal(tr(
                    host,
                    "hint.shift_to_view",
                    "Hold Shift to see inside",
                    &[],
                )),
                LINE_DARK_GRAY,
            ));
            return Flow::Continue;
        };
        SHOWING_FULL.store(full, Ordering::Relaxed);

        if host.setting_choice(SETTING_VANILLA_LIST).unwrap_or(0) == 0 {
            event.elements.retain(|e| !is_vanilla_contents_line(e));
        }

        let grid = if full {
            contents.full_grid()
        } else {
            contents.compact_grid()
        };
        let [w, h] = grid.panel_size();
        // Under the name, above everything else (enchantments, lore, other mods' lines).
        let at = 1.min(event.elements.len());
        event.elements.insert(
            at,
            TooltipElement::Image(TooltipImage {
                source: TooltipImageSource::ItemPart(event.stack.clone()),
                size: [w, h + layout::GAP_BELOW],
            }),
        );
        let used = contents.slots.len();
        let summary = tr(
            host,
            "summary",
            "{used}/{capacity} slots · {items} items",
            &[
                ("used", used.to_string()),
                ("capacity", contents.capacity.to_string()),
                ("items", contents.items().to_string()),
            ],
        );
        event.elements.insert(
            at + 1,
            TooltipElement::Text(Text::literal(summary), LINE_GRAY),
        );
        // Say what Shift does, unless it is already held or only opens the preview.
        if !shift_held(host) && host.setting_choice(SETTING_VIEW).unwrap_or(0) != 2 {
            let hint = if full {
                tr(host, "hint.shift_compact", "Shift: merged view", &[])
            } else {
                tr(host, "hint.shift_slots", "Shift: slot view", &[])
            };
            event.elements.insert(
                at + 2,
                TooltipElement::Text(Text::literal(hint), LINE_DARK_GRAY),
            );
        }
        Flow::Continue
    }
}
