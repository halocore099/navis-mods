//! The in-game settings panel: one vanilla-style window with a tab per tool, opened over the
//! running game (a mod screen, which doesn't pause it) so every change shows behind it at once.
//! Layout and slider maths are plain functions, tested below; drawing and input use the game's
//! own button and slider sprites.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use mod_api::client::widgets::{Button, Outcome, WidgetId, Widgets};
use mod_api::{ClientHost, DrawContext, Text};

use crate::MOD_ID;
use crate::specs::{self, Kind, TABS};

/// The window's size, in GUI pixels.
pub const W: f32 = 260.0;
pub const H: f32 = 206.0;
/// The gap kept between the window's edge and what is inside it.
const PAD: f32 = 8.0;
/// A widget row's height, and the step from one row to the next.
const ROW: f32 = 20.0;
const ROW_STEP: f32 = 24.0;
/// Where the tab row and the first setting row start, from the window's top.
const TABS_TOP: f32 = 30.0;
const ROWS_TOP: f32 = 56.0;
/// The slider handle's width.
const HANDLE: f32 = 8.0;

/// The gap kept between the window and the screen's right edge.
const MARGIN: f32 = 12.0;

/// The window's rectangle on a GUI `size` wide and high: against the right edge and centred
/// up and down, on whole pixels, so the player in the middle of the screen stays in view for
/// the preview. On a screen too narrow for that, centred.
pub fn window(size: [f32; 2]) -> [f32; 4] {
    let centred = ((size[0] - W) / 2.0).floor();
    let right = (size[0] - W - MARGIN).floor();
    // Right-aligned only when that clears the middle third of the screen.
    let x = if right >= size[0] * 2.0 / 3.0 - W / 3.0 && right > centred {
        right
    } else {
        centred
    };
    [x, ((size[1] - H) / 2.0).floor(), W, H]
}

/// Tab `index`'s button in window `win`: five across, 3 pixels apart.
pub fn tab_rect(win: [f32; 4], index: usize) -> [f32; 4] {
    let gap = 3.0;
    let n = TABS.len() as f32;
    let width = ((W - 2.0 * PAD - gap * (n - 1.0)) / n).floor();
    [
        win[0] + PAD + index as f32 * (width + gap),
        win[1] + TABS_TOP,
        width,
        ROW,
    ]
}

/// Setting row `row`'s rectangle.
pub fn row_rect(win: [f32; 4], row: usize) -> [f32; 4] {
    [
        win[0] + PAD,
        win[1] + ROWS_TOP + row as f32 * ROW_STEP,
        W - 2.0 * PAD,
        ROW,
    ]
}

/// The bottom buttons: Reset on the left, Done on the right.
pub fn bottom_rects(win: [f32; 4]) -> ([f32; 4], [f32; 4]) {
    let width = ((W - 2.0 * PAD - 6.0) / 2.0).floor();
    let y = win[1] + H - PAD - ROW;
    (
        [win[0] + PAD, y, width, ROW],
        [win[0] + W - PAD - width, y, width, ROW],
    )
}

/// The peek button, in the window's top right corner.
pub fn peek_rect(win: [f32; 4]) -> [f32; 4] {
    [win[0] + W - PAD - 48.0, win[1] + 5.0, 48.0, ROW]
}

pub fn inside(rect: [f32; 4], at: [f32; 2]) -> bool {
    at[0] >= rect[0] && at[0] < rect[0] + rect[2] && at[1] >= rect[1] && at[1] < rect[1] + rect[3]
}

/// The value a slider `rect` wide gives at mouse x `x`, on its step.
pub fn slider_value(rect: [f32; 4], x: f32, min: f64, max: f64, step: f64) -> f64 {
    let travel = f64::from(rect[2] - HANDLE).max(1.0);
    let t = (f64::from(x - rect[0] - HANDLE / 2.0) / travel).clamp(0.0, 1.0);
    crate::maths::snap(min + t * (max - min), step).clamp(min, max)
}

/// Where a slider's handle sits for `value`: its left edge.
pub fn handle_x(rect: [f32; 4], value: f64, min: f64, max: f64) -> f32 {
    let t = if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // On whole pixels, as the game's own sliders place theirs.
    rect[0] + ((t as f32) * (rect[2] - HANDLE)).floor()
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Tab(usize),
    Toggle(&'static str),
    Reset,
    Done,
    Peek,
}

/// Buttons as built: the toolkit, what each does, and the tab, peek state and GUI size they
/// were laid out for.
type Built = (Widgets, Vec<(WidgetId, Action)>, (usize, bool, [u32; 2]));

/// The panel while it is open.
pub struct Panel {
    pub open: bool,
    pub tab: usize,
    /// The window is hidden, so only the preview shows (and the button to bring it back).
    pub peek: bool,
    /// The slider being dragged.
    dragging: Option<&'static str>,
    /// Done was pressed; closed at the next client tick, which may close screens.
    pub close_requested: bool,
    /// The buttons as last built, what each does, and for which tab, peek state and size.
    widgets: Option<Built>,
    /// The GUI size at the last draw, for laying out input.
    size: [f32; 2],
}

static PANEL: Mutex<Panel> = Mutex::new(Panel {
    open: false,
    tab: 0,
    peek: false,
    dragging: None,
    close_requested: false,
    widgets: None,
    size: [0.0, 0.0],
});

/// Slider values being dragged, read in place of the saved ones until the drag ends.
static DRAGGED: Mutex<BTreeMap<&'static str, f64>> = Mutex::new(BTreeMap::new());

pub fn panel() -> MutexGuard<'static, Panel> {
    PANEL.lock().unwrap_or_else(|p| p.into_inner())
}

fn dragged() -> MutexGuard<'static, BTreeMap<&'static str, f64>> {
    DRAGGED.lock().unwrap_or_else(|p| p.into_inner())
}

/// A slider's value while it is dragged.
pub fn dragged_value(key: &str) -> Option<f64> {
    dragged().get(key).copied()
}

/// The tab being previewed: the panel's, while it is open.
pub fn preview() -> Option<usize> {
    let p = panel();
    p.open.then_some(p.tab)
}

fn tr(host: &dyn ClientHost, key: &str, english: &str) -> String {
    host.translate(key).unwrap_or_else(|| english.to_string())
}

fn setting_label(host: &dyn ClientHost, key: &str) -> String {
    tr(host, &format!("{MOD_ID}.setting.{key}"), key)
}

fn toggle_label(host: &dyn ClientHost, key: &str) -> String {
    let on = host
        .setting_bool(key)
        .unwrap_or(match specs::spec(key).map(|s| s.kind) {
            Some(Kind::Toggle { default }) => default,
            _ => false,
        });
    let state = if on {
        tr(host, "options.on", "ON")
    } else {
        tr(host, "options.off", "OFF")
    };
    format!("{}: {state}", setting_label(host, key))
}

/// The buttons for the current tab: tabs, toggles, Reset, Done and peek (only peek while peeking).
fn build(
    host: &dyn ClientHost,
    win: [f32; 4],
    tab: usize,
    peek: bool,
) -> (Widgets, Vec<(WidgetId, Action)>) {
    let mut widgets = Widgets::new();
    let mut actions = Vec::new();
    let peek_label = if peek {
        tr(host, "navis_camera.panel.show", "Show")
    } else {
        tr(host, "navis_camera.panel.peek", "Peek")
    };
    actions.push((
        widgets.add_button(Button::new(peek_rect(win), Text::literal(peek_label))),
        Action::Peek,
    ));
    if peek {
        return (widgets, actions);
    }
    for (index, (name, _)) in TABS.iter().enumerate() {
        let label = tr(host, &format!("navis_camera.panel.tab.{name}"), name);
        let id = widgets.add_button(Button::new(tab_rect(win, index), Text::literal(label)));
        if index == tab
            && let Some(button) = widgets.button_mut(id)
        {
            // The open tab shows pressed in, as a greyed button.
            button.active = false;
        }
        actions.push((id, Action::Tab(index)));
    }
    for (row, key) in TABS[tab].1.iter().enumerate() {
        if let Some(Kind::Toggle { .. }) = specs::spec(key).map(|s| s.kind) {
            let label = Text::literal(toggle_label(host, key));
            actions.push((
                widgets.add_button(Button::new(row_rect(win, row), label)),
                Action::Toggle(key),
            ));
        }
    }
    let (reset, done) = bottom_rects(win);
    let reset_label = tr(host, "navis_camera.panel.reset", "Reset tab");
    let done_label = tr(host, "gui.done", "Done");
    actions.push((
        widgets.add_button(Button::new(reset, Text::literal(reset_label))),
        Action::Reset,
    ));
    actions.push((
        widgets.add_button(Button::new(done, Text::literal(done_label))),
        Action::Done,
    ));
    (widgets, actions)
}

/// Rebuild the buttons when the tab, peek state or screen size changed since they were built.
fn ensure_widgets(p: &mut Panel, host: &dyn ClientHost, size: [f32; 2]) {
    let shape = (p.tab, p.peek, [size[0] as u32, size[1] as u32]);
    if p.widgets
        .as_ref()
        .is_some_and(|(_, _, built)| *built == shape)
    {
        return;
    }
    let (widgets, actions) = build(host, window(size), p.tab, p.peek);
    p.widgets = Some((widgets, actions, shape));
}

/// Forget the buttons so the next frame builds them again (after a toggle changed a label).
fn invalidate(p: &mut Panel) {
    p.widgets = None;
}

/// The vanilla container window: black outline with cut corners, light top-left bevel, dark
/// bottom-right bevel, `#C6C6C6` face.
fn draw_window(draw: &mut dyn DrawContext, [x, y, w, h]: [f32; 4]) {
    let black = 0xFF00_0000;
    draw.fill([x + 1.0, y, w - 2.0, 1.0], black);
    draw.fill([x + 1.0, y + h - 1.0, w - 2.0, 1.0], black);
    draw.fill([x, y + 1.0, 1.0, h - 2.0], black);
    draw.fill([x + w - 1.0, y + 1.0, 1.0, h - 2.0], black);
    draw.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], 0xFFC6_C6C6);
    draw.fill([x + 1.0, y + 1.0, w - 3.0, 2.0], 0xFFFF_FFFF);
    draw.fill([x + 1.0, y + 1.0, 2.0, h - 3.0], 0xFFFF_FFFF);
    draw.fill([x + 2.0, y + h - 3.0, w - 3.0, 2.0], 0xFF55_5555);
    draw.fill([x + w - 3.0, y + 2.0, 2.0, h - 3.0], 0xFF55_5555);
}

/// One slider row: the game's slider track and handle, the label centred on it.
fn draw_slider(
    draw: &mut dyn DrawContext,
    rect: [f32; 4],
    label: &str,
    value: f64,
    (min, max): (f64, f64),
    hover: bool,
) {
    let track = if hover {
        "gui/sprites/widget/slider_highlighted"
    } else {
        "gui/sprites/widget/slider"
    };
    draw.gui_nine_slice(track, rect, 0xFFFF_FFFF);
    let hx = handle_x(rect, value, min, max);
    let handle = if hover {
        "gui/sprites/widget/slider_handle_highlighted"
    } else {
        "gui/sprites/widget/slider_handle"
    };
    draw.gui_nine_slice(handle, [hx, rect[1], HANDLE, rect[3]], 0xFFFF_FFFF);
    let width = draw.text_width(label);
    let at = [
        rect[0] + (rect[2] - width) / 2.0,
        rect[1] + (rect[3] - 8.0) / 2.0,
    ];
    draw.text(label, at, 0xFFFF_FFFF, true);
}

/// A range setting's value now: dragged, saved, or its default.
pub fn range_value(host: &dyn ClientHost, key: &str) -> f64 {
    let default = match specs::spec(key).map(|s| s.kind) {
        Some(Kind::Range { default, .. }) => default,
        _ => 0.0,
    };
    dragged_value(key)
        .or_else(|| host.setting_f64(key).filter(|v| v.is_finite()))
        .unwrap_or(default)
}

/// Draw the panel, `mouse` in GUI pixels.
pub fn draw(host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2]) {
    let size = draw.size();
    let win = window(size);
    let mut p = panel();
    p.size = size;
    ensure_widgets(&mut p, host, size);
    if !p.peek {
        draw_window(draw, win);
        let title = tr(host, "navis_camera.panel.title", "Navi's Camera");
        draw.text(&title, [win[0] + PAD, win[1] + 11.0], 0xFF40_4040, false);
        for (row, key) in TABS[p.tab].1.iter().enumerate() {
            if let Some(Kind::Range { min, max, step, .. }) = specs::spec(key).map(|s| s.kind) {
                let rect = row_rect(win, row);
                let value = range_value(host, key);
                let label = format!(
                    "{}: {}",
                    setting_label(host, key),
                    specs::format(value, step)
                );
                let hover = p.dragging == Some(key) || inside(rect, mouse);
                draw_slider(draw, rect, &label, value, (min, max), hover);
            }
        }
    }
    if let Some((widgets, _, _)) = p.widgets.as_mut() {
        let _ = widgets.draw(draw, host, mouse);
    }
}

/// The slider under `at` on the current tab, with its range.
fn slider_at(
    p: &Panel,
    size: [f32; 2],
    at: [f32; 2],
) -> Option<(&'static str, [f32; 4], f64, f64, f64)> {
    if p.peek {
        return None;
    }
    let win = window(size);
    TABS[p.tab]
        .1
        .iter()
        .enumerate()
        .find_map(|(row, key)| match specs::spec(key)?.kind {
            Kind::Range { min, max, step, .. } if inside(row_rect(win, row), at) => {
                Some((*key, row_rect(win, row), min, max, step))
            }
            _ => None,
        })
}

/// Keep `key`'s value.
fn save(host: &dyn ClientHost, key: &str, value: &str) {
    host.set_setting(MOD_ID, key, value);
}

fn save_range(host: &dyn ClientHost, key: &'static str) {
    if let (Some(value), Some(Kind::Range { step, .. })) =
        (dragged().remove(key), specs::spec(key).map(|s| s.kind))
    {
        save(host, key, &specs::format(value, step));
    }
}

/// A mouse press at `at`; true when the panel took it.
pub fn mouse_pressed(host: &dyn ClientHost, at: [f32; 2], button: i32, modifiers: u32) -> bool {
    let mut p = panel();
    let size = p.size;
    ensure_widgets(&mut p, host, size);
    if button == 0
        && let Some((key, rect, min, max, step)) = slider_at(&p, size, at)
    {
        p.dragging = Some(key);
        dragged().insert(key, slider_value(rect, at[0], min, max, step));
        return true;
    }
    let Some((widgets, actions, _)) = p.widgets.as_mut() else {
        return false;
    };
    let outcome = widgets.mouse_pressed(host, at, button, modifiers);
    if let Outcome::Pressed(id) = outcome
        && let Some(action) = actions.iter().find(|(w, _)| *w == id).map(|(_, a)| *a)
    {
        act(&mut p, host, action);
    }
    outcome.handled()
}

fn act(p: &mut Panel, host: &dyn ClientHost, action: Action) {
    match action {
        Action::Tab(tab) => p.tab = tab,
        Action::Peek => p.peek = !p.peek,
        Action::Done => p.close_requested = true,
        Action::Toggle(key) => {
            let on = host
                .setting_bool(key)
                .unwrap_or(match specs::spec(key).map(|s| s.kind) {
                    Some(Kind::Toggle { default }) => default,
                    _ => false,
                });
            save(host, key, if on { "false" } else { "true" });
        }
        Action::Reset => {
            for key in TABS[p.tab].1 {
                dragged().remove(key);
                match specs::spec(key).map(|s| s.kind) {
                    Some(Kind::Range { step, default, .. }) => {
                        save(host, key, &specs::format(default, step))
                    }
                    Some(Kind::Toggle { default }) => {
                        save(host, key, if default { "true" } else { "false" })
                    }
                    None => {}
                }
            }
        }
    }
    invalidate(p);
}

/// A drag to `at`; true when the panel took it.
pub fn mouse_dragged(host: &dyn ClientHost, at: [f32; 2], button: i32) -> bool {
    let mut p = panel();
    let size = p.size;
    if let Some(key) = p.dragging {
        if let Some(Kind::Range { min, max, step, .. }) = specs::spec(key).map(|s| s.kind) {
            let win = window(size);
            if let Some(row) = TABS[p.tab].1.iter().position(|k| *k == key) {
                dragged().insert(key, slider_value(row_rect(win, row), at[0], min, max, step));
            }
        }
        return true;
    }
    p.widgets
        .as_mut()
        .is_some_and(|(widgets, _, _)| widgets.mouse_dragged(host, at, button).handled())
}

/// A release: a dragged slider keeps its value.
pub fn mouse_released(host: &dyn ClientHost, button: i32) -> bool {
    let mut p = panel();
    if let Some(key) = p.dragging.take() {
        save_range(host, key);
        return true;
    }
    p.widgets
        .as_mut()
        .is_some_and(|(widgets, _, _)| widgets.mouse_released(button).handled())
}

/// The wheel over a slider moves it a step a notch, and keeps the value.
pub fn mouse_scrolled(host: &dyn ClientHost, at: [f32; 2], scroll: f64) -> bool {
    let p = panel();
    let size = p.size;
    let Some((key, _, min, max, step)) = slider_at(&p, size, at) else {
        return false;
    };
    drop(p);
    let now = range_value(host, key);
    let next = (now + scroll.signum() * step).clamp(min, max);
    save(host, key, &specs::format(next, step));
    true
}

/// Close bookkeeping: keep a value still being dragged, forget the buttons.
pub fn closed(host: &dyn ClientHost) {
    let mut p = panel();
    if let Some(key) = p.dragging.take() {
        save_range(host, key);
    }
    p.open = false;
    p.peek = false;
    p.close_requested = false;
    p.widgets = None;
    dragged().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_centred_and_everything_fits_inside() {
        // Wide enough: against the right edge.
        assert_eq!(window([960.0, 540.0]), [688.0, 167.0, W, H]);
        // Too narrow to clear the middle: centred.
        let win = window([480.0, 270.0]);
        assert_eq!(win, [110.0, 32.0, W, H]);
        let last_tab = tab_rect(win, TABS.len() - 1);
        assert!(last_tab[0] + last_tab[2] <= win[0] + W - PAD);
        let most_rows = TABS.iter().map(|(_, keys)| keys.len()).max().unwrap();
        let last_row = row_rect(win, most_rows - 1);
        let (reset, done) = bottom_rects(win);
        assert!(last_row[1] + last_row[3] < reset[1]);
        assert!(reset[0] + reset[2] < done[0]);
        assert!(done[1] + done[3] <= win[1] + H);
    }

    #[test]
    fn sliders_map_the_mouse_onto_their_range_and_back() {
        let rect = [10.0, 0.0, 108.0, 20.0];
        // Handle centred on the mouse: the left end is min, the right end is max.
        assert_eq!(slider_value(rect, 14.0, 0.0, 100.0, 1.0), 0.0);
        assert_eq!(slider_value(rect, 114.0, 0.0, 100.0, 1.0), 100.0);
        assert_eq!(slider_value(rect, 64.0, 0.0, 100.0, 1.0), 50.0);
        assert_eq!(slider_value(rect, -50.0, 0.0, 100.0, 1.0), 0.0);
        assert_eq!(handle_x(rect, 50.0, 0.0, 100.0), 60.0);
        assert_eq!(handle_x(rect, 0.0, 0.0, 100.0), 10.0);
        // Steps hold: 0..=1 in 0.25s.
        assert_eq!(slider_value(rect, 40.0, 0.0, 1.0, 0.25), 0.25);
    }

    #[test]
    fn hits_test_inside_the_rectangle() {
        assert!(inside([0.0, 0.0, 10.0, 10.0], [0.0, 9.9]));
        assert!(!inside([0.0, 0.0, 10.0, 10.0], [10.0, 5.0]));
    }
}
