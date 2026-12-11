//! Navi's Shulker Tooltips: see what a shulker box holds right in its tooltip.
//!
//! * The preview sits **inside** the normal tooltip, laid out by the game with every other line,
//!   drawn as a vanilla-style container panel (grey face, bevelled edges, sunken slots) tinted in
//!   the box's dye colour.
//! * **Merged view** by default: identical stacks are added up and sorted largest first, so a box
//!   of 27 stacks of cobblestone is one icon marked `1.7k`. **Hold Shift** for the box's real
//!   slot layout. A setting shows nothing until Shift is held instead.
//! * Vanilla's "64 x Oak Log ... and N more..." lines are replaced by a short "Contains N
//!   stacks" line and key hints.
//!
//! Everything is read from the stack's own `minecraft:container` component on the client: no
//! network traffic, no files, no mixins. It uses the portable mod API only, so it ships as a
//! sandboxed WebAssembly `.hmod`.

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

use crate::layout::{Grid, SLOT, compact_label, java_format, lighten, mul};

const MOD_ID: &str = "navis_shulker_tooltips";

/// Setting: when the preview shows.
const SETTING_SHOW: &str = "show";
/// Setting: tint the panel in the box's colour.
const SETTING_COLOR: &str = "color";

/// Slots in a shulker box.
const SHULKER_SLOTS: usize = 27;
/// Vanilla lists this many stacks as text before its "and N more..." line.
const VANILLA_LISTED: usize = 5;

/// Vanilla's grey for tooltip lines, as `TooltipElement::Text` takes a colour: the bytes
/// `[r, g, b, a]` read little-endian, so `0xAABBGGRR` (not the `0xAARRGGBB` that `fill` takes).
const LINE_GRAY: u32 = rgba(0xAA, 0xAA, 0xAA, 0xFF);

/// A colour packed as `TooltipElement::Text` reads it.
const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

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

/// Whether the preview gathered for the current tooltip is the full slot grid (else merged).
/// Gather and draw run in the same frame; this carries the choice from one to the other.
static SHOWING_FULL: AtomicBool = AtomicBool::new(false);

/// What a box holds: each filled slot and the stack in it.
struct Contents {
    slots: Vec<(usize, ItemStack)>,
    /// How many slots the container has (27 for a shulker box).
    capacity: usize,
}

impl Contents {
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

    fn grid(&self, full: bool) -> Grid {
        if full {
            Grid::slots(self.capacity)
        } else {
            Grid::compact(self.merged().len())
        }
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
    slots.sort_by_key(|(slot, _)| *slot);
    let highest = slots.iter().map(|(s, _)| *s).max().unwrap_or(0);
    Some(Contents {
        slots,
        capacity: SHULKER_SLOTS.max(highest + 1),
    })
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

/// The panel tint for `stack`: its dye's, lightened so dark boxes stay readable, or plain grey.
fn tint_of(host: &dyn ClientHost, stack: &ItemStack) -> u32 {
    if host.setting_choice(SETTING_COLOR).unwrap_or(0) != 0 {
        return 0xFF_FFFF;
    }
    let tint = TINTS
        .get()
        .and_then(|t| t.get(&stack.item()).copied())
        .unwrap_or(PLAIN_TINT);
    lighten(tint, 35)
}

fn shift_held(host: &dyn ClientHost) -> bool {
    host.modifiers().shift()
        || host.is_key_down("key.keyboard.left.shift")
        || host.is_key_down("key.keyboard.right.shift")
}

/// Which view to show now: `Some(true)` the slot layout, `Some(false)` merged, `None` none.
fn view_now(host: &dyn ClientHost) -> Option<bool> {
    let shift = shift_held(host);
    match host.setting_choice(SETTING_SHOW).unwrap_or(0) {
        // Always: merged, Shift for the slot layout.
        0 => Some(shift),
        // Only while Shift is held: merged, Alt+Shift for the slot layout.
        _ => shift.then(|| host.modifiers().alt()),
    }
}

/// This mod's line `key`, English when the language has none, `%s` filled from `args`.
fn tr(host: &dyn ClientHost, key: &str, english: &str, args: &[String]) -> String {
    let pattern = host
        .translate(&format!("{MOD_ID}.{key}"))
        .unwrap_or_else(|| english.to_string());
    java_format(&pattern, args)
}

/// `text` in the named chat colour (`"gold"`, `"gray"`, ...).
fn colored(text: &str, color: &str) -> Text {
    let mut text = Text::literal(text);
    text.style.color = Some(color.to_string());
    text
}

/// A text component's characters, children included (translations resolved, arguments not).
fn plain(host: &dyn ClientHost, text: &Text) -> String {
    let mut out = match &text.content {
        TextContent::Literal(literal) => literal.clone(),
        TextContent::Translatable { key, fallback, .. } => host
            .translate(key)
            .or_else(|| fallback.clone())
            .unwrap_or_else(|| key.clone()),
        _ => String::new(),
    };
    for child in &text.children {
        out.push_str(&plain(host, child));
    }
    out
}

/// Vanilla's own lines for these contents (`ItemContainerContents.addToTooltip`): "count x name"
/// for the first five stacks by slot, then "and N more...". Horizon hands them over as finished
/// text, so they are recognised by what they say.
fn vanilla_lines(host: &dyn ClientHost, contents: &Contents) -> Vec<String> {
    let each = host
        .translate("item.container.item_count")
        .unwrap_or_else(|| "%s x %s".into());
    let mut lines: Vec<String> = contents
        .slots
        .iter()
        .take(VANILLA_LISTED)
        .map(|(_, s)| java_format(&each, &[s.count().to_string(), host.hover_name(s)]))
        .collect();
    if contents.slots.len() > VANILLA_LISTED {
        let more = host
            .translate("item.container.more_items")
            .unwrap_or_else(|| "and %s more...".into());
        lines.push(java_format(
            &more,
            &[(contents.slots.len() - VANILLA_LISTED).to_string()],
        ));
    }
    lines
}

/// A tooltip text line in `color`.
///
/// Built through a function pointer, not `TooltipElement::Text(text, color)`: the mod tools read
/// that call as a field-by-field literal of the `Text` struct, and the launcher then refuses the
/// mod on any build where `Text` gained a field.
fn line_element(text: Text, color: u32) -> TooltipElement {
    let make: fn(Text, u32) -> TooltipElement = TooltipElement::Text;
    make(text, color)
}

/// Removes vanilla's contents lines from `elements`.
fn remove_vanilla_lines(
    host: &dyn ClientHost,
    contents: &Contents,
    elements: &mut Vec<TooltipElement>,
) {
    let mut expected = vanilla_lines(host, contents);
    elements.retain(|element| {
        // `..`, not `_`: see `line_element`.
        let TooltipElement::Text(text, ..) = element else {
            return true;
        };
        let line = plain(host, text);
        match expected.iter().position(|e| e.trim() == line.trim()) {
            Some(i) => {
                expected.remove(i);
                false
            }
            None => true,
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Drawing: a vanilla-style container panel, in GUI pixels.
// ---------------------------------------------------------------------------------------------

/// The panel `[x, y, w, h]`: black outline with cut corners, light top-left bevel, dark
/// bottom-right bevel and a `#C6C6C6` face, all multiplied by `tint`.
fn draw_panel(draw: &mut dyn DrawContext, rect: [f32; 4], tint: u32) {
    let [x, y, w, h] = rect;
    let black = 0xFF00_0000;
    draw.fill([x + 1.0, y, w - 2.0, 1.0], black);
    draw.fill([x + 1.0, y + h - 1.0, w - 2.0, 1.0], black);
    draw.fill([x, y + 1.0, 1.0, h - 2.0], black);
    draw.fill([x + w - 1.0, y + 1.0, 1.0, h - 2.0], black);
    draw.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], mul(0xC6, tint));
    draw.fill([x + 1.0, y + 1.0, w - 3.0, 2.0], mul(0xFF, tint));
    draw.fill([x + 1.0, y + 1.0, 2.0, h - 3.0], mul(0xFF, tint));
    draw.fill([x + 2.0, y + h - 3.0, w - 3.0, 2.0], mul(0x55, tint));
    draw.fill([x + w - 3.0, y + 2.0, 2.0, h - 3.0], mul(0x55, tint));
}

/// One sunken 18 x 18 slot with its top-left at `(x, y)`.
fn draw_slot(draw: &mut dyn DrawContext, x: f32, y: f32, tint: u32) {
    draw.fill([x, y, SLOT, SLOT], mul(0x8B, tint));
    draw.fill([x, y, SLOT - 1.0, 1.0], mul(0x37, tint));
    draw.fill([x, y, 1.0, SLOT - 1.0], mul(0x37, tint));
    draw.fill([x + 1.0, y + SLOT - 1.0, SLOT - 1.0, 1.0], mul(0xFF, tint));
    draw.fill([x + SLOT - 1.0, y + 1.0, 1.0, SLOT - 1.0], mul(0xFF, tint));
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
        let tint = tint_of(host, event.stack);
        let origin = event.origin;
        let draw = &mut *event.draw;

        let grid = contents.grid(full);
        let [w, h] = grid.panel_size();
        draw_panel(draw, [origin[0], origin[1], w, h], tint);
        // The slot view shows every slot, free ones included; the merged view only what is there.
        let shown = if full {
            grid.cells()
        } else {
            contents.merged().len()
        };
        for cell in 0..shown {
            let [x, y] = grid.cell_origin(cell, origin);
            draw_slot(draw, x, y, tint);
        }
        if full {
            for (slot, stack) in &contents.slots {
                if *slot < grid.cells() {
                    let [x, y] = grid.cell_origin(*slot, origin);
                    draw.gui_draw_item_with(stack, [x + 1.0, y + 1.0], None);
                }
            }
        } else {
            for (cell, (stack, total)) in contents.merged().iter().enumerate() {
                let [x, y] = grid.cell_origin(cell, origin);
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
                SETTING_SHOW,
                format!("{MOD_ID}.setting.show"),
                [
                    format!("{MOD_ID}.setting.show.always"),
                    format!("{MOD_ID}.setting.show.shift"),
                ],
                0,
            )
            .tooltip(format!("{MOD_ID}.setting.show.tooltip")),
        );
        let _ = r.register_setting(
            SettingSpec::choice(
                SETTING_COLOR,
                format!("{MOD_ID}.setting.color"),
                [
                    format!("{MOD_ID}.setting.color.box"),
                    format!("{MOD_ID}.setting.color.plain"),
                ],
                0,
            )
            .tooltip(format!("{MOD_ID}.setting.color.tooltip")),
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
        log::info!(
            "Navi's Shulker Tooltips loaded: previews for {} shulker box items",
            tints.len()
        );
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
        // Right under the name, above enchantments, lore and other mods' lines.
        let at = 1.min(event.elements.len());
        let Some(contents) = contents_of(host, event.stack) else {
            let empty = tr(host, "empty", "Empty", &[]);
            event
                .elements
                .insert(at, line_element(Text::literal(empty), LINE_GRAY));
            return Flow::Continue;
        };
        remove_vanilla_lines(host, &contents, event.elements);

        let mut added = Vec::new();
        let view = view_now(host);
        if let Some(full) = view {
            SHOWING_FULL.store(full, Ordering::Relaxed);
            let [w, h] = contents.grid(full).panel_size();
            added.push(TooltipElement::Image(TooltipImage {
                source: TooltipImageSource::ItemPart(event.stack.clone()),
                size: [w, h + layout::GAP_BELOW],
            }));
        } else {
            let stacks = contents.slots.len();
            let line = tr(
                host,
                "contains",
                "Contains %s stack(s)",
                &[stacks.to_string()],
            );
            added.push(line_element(Text::literal(line), LINE_GRAY));
        }

        // Key hints for what is not on screen yet.
        let always = host.setting_choice(SETTING_SHOW).unwrap_or(0) == 0;
        let hints: &[(&str, &str, &str)] = match (always, view) {
            (true, Some(false)) => &[("Shift", "hint.slots", "view slot layout")],
            (false, None) => &[
                ("Shift", "hint.merged", "view contents"),
                ("Alt+Shift", "hint.slots", "view slot layout"),
            ],
            (false, Some(false)) => &[("Alt+Shift", "hint.slots", "view slot layout")],
            _ => &[],
        };
        for (keys, key, english) in hints {
            let what = tr(host, key, english, &[]);
            let line = colored(keys, "gold").append(colored(&format!(": {what}"), "gray"));
            // `u32::MAX`: each part keeps its own colour.
            added.push(line_element(line, u32::MAX));
        }

        for (i, element) in added.into_iter().enumerate() {
            event.elements.insert(at + i, element);
        }
        Flow::Continue
    }
}
