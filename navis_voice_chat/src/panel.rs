//! The voice settings panel: a vanilla-style window over the running game (a mod screen) with
//! the activation mode, a live microphone meter with the voice-activation threshold on it,
//! gain and volume sliders, and the microphone and speaker pickers.

use std::sync::{Mutex, MutexGuard};

use mod_api::client::widgets::{Button, Outcome, WidgetId, Widgets};
use mod_api::{ClientHost, DrawContext, Text};

/// The window's size, in GUI pixels.
pub const W: f32 = 270.0;
pub const H: f32 = 236.0;
const PAD: f32 = 8.0;
const ROW: f32 = 20.0;
const ROW_STEP: f32 = 24.0;
const ROWS_TOP: f32 = 28.0;
const HANDLE: f32 = 8.0;

/// A slider row: its setting, range and step.
#[derive(Clone, Copy)]
pub struct Slider {
    pub key: &'static str,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub default: f64,
}

pub const THRESHOLD: Slider = Slider {
    key: "threshold",
    min: -60.0,
    max: 0.0,
    step: 1.0,
    default: -40.0,
};
pub const MIC_GAIN: Slider = Slider {
    key: "mic_gain",
    min: 0.0,
    max: 3.0,
    step: 0.05,
    default: 1.0,
};
pub const VOLUME: Slider = Slider {
    key: "volume",
    min: 0.0,
    max: 2.0,
    step: 0.05,
    default: 1.0,
};

/// What's on each row, top to bottom.
#[derive(Clone, Copy, PartialEq)]
pub enum Row {
    Activation,
    Meter,
    Slider(&'static str),
    Input,
    Output,
}

pub const ROWS: [Row; 7] = [
    Row::Activation,
    Row::Slider("threshold"),
    Row::Meter,
    Row::Slider("mic_gain"),
    Row::Slider("volume"),
    Row::Input,
    Row::Output,
];

pub fn slider(key: &str) -> Option<Slider> {
    [THRESHOLD, MIC_GAIN, VOLUME]
        .into_iter()
        .find(|s| s.key == key)
}

/// The window on a GUI `size`: centred, on whole pixels.
pub fn window(size: [f32; 2]) -> [f32; 4] {
    [
        ((size[0] - W) / 2.0).floor(),
        ((size[1] - H) / 2.0).floor(),
        W,
        H,
    ]
}

pub fn row_rect(win: [f32; 4], row: usize) -> [f32; 4] {
    [
        win[0] + PAD,
        win[1] + ROWS_TOP + row as f32 * ROW_STEP,
        W - 2.0 * PAD,
        ROW,
    ]
}

fn done_rect(win: [f32; 4]) -> [f32; 4] {
    [win[0] + W - PAD - 80.0, win[1] + H - PAD - ROW, 80.0, ROW]
}

pub fn inside(rect: [f32; 4], at: [f32; 2]) -> bool {
    at[0] >= rect[0] && at[0] < rect[0] + rect[2] && at[1] >= rect[1] && at[1] < rect[1] + rect[3]
}

/// A slider's value at mouse x `x`, on its step.
pub fn slider_value(rect: [f32; 4], x: f32, s: Slider) -> f64 {
    let travel = f64::from(rect[2] - HANDLE).max(1.0);
    let t = (f64::from(x - rect[0] - HANDLE / 2.0) / travel).clamp(0.0, 1.0);
    snap(s.min + t * (s.max - s.min), s.step).clamp(s.min, s.max)
}

pub fn snap(v: f64, step: f64) -> f64 {
    (v / step).round() * step
}

fn fraction(value: f64, min: f64, max: f64) -> f32 {
    if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Settings as text: on its step, with the step's digits.
pub fn format(value: f64, step: f64) -> String {
    let digits = (0..4)
        .find(|&d| {
            let scaled = step * 10f64.powi(d);
            (scaled - scaled.round()).abs() < 1e-9
        })
        .unwrap_or(4) as usize;
    format!("{:.*}", digits, snap(value, step))
}

/// What a button does.
#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    ToggleActivation,
    NextInput,
    NextOutput,
    Done,
}

/// What the panel shows that the mod knows: filled in by the caller each frame.
pub struct View {
    pub push_to_talk: bool,
    pub input: String,
    pub output: String,
    pub mic_level: f32,
    pub sending: bool,
    pub status: String,
    pub status_good: bool,
}

/// Buttons as built: the toolkit, what each does, and the labels they were built with.
type Built = (Widgets, Vec<(WidgetId, Action)>, Vec<String>);

pub struct Panel {
    pub open: bool,
    pub close_requested: bool,
    dragging: Option<&'static str>,
    /// A slider value being dragged, saved when let go.
    pub dragged: Option<(&'static str, f64)>,
    widgets: Option<Built>,
    size: [f32; 2],
}

static PANEL: Mutex<Panel> = Mutex::new(Panel {
    open: false,
    close_requested: false,
    dragging: None,
    dragged: None,
    widgets: None,
    size: [0.0, 0.0],
});

pub fn panel() -> MutexGuard<'static, Panel> {
    PANEL.lock().unwrap_or_else(|p| p.into_inner())
}

fn tr(host: &dyn ClientHost, key: &str, english: &str) -> String {
    host.translate(&format!("navis_voice_chat.{key}"))
        .unwrap_or_else(|| english.to_string())
}

/// The value of slider `s`: being dragged, saved, or its default.
pub fn value(host: &dyn ClientHost, s: Slider) -> f64 {
    if let Some((key, v)) = panel_dragged()
        && key == s.key
    {
        return v;
    }
    host.setting_f64(s.key)
        .filter(|v| v.is_finite())
        .unwrap_or(s.default)
}

fn panel_dragged() -> Option<(&'static str, f64)> {
    // Read without holding the lock across the caller's work.
    PANEL.try_lock().ok().and_then(|p| p.dragged)
}

fn labels(host: &dyn ClientHost, view: &View) -> Vec<String> {
    let mode = if view.push_to_talk {
        tr(host, "panel.mode.ptt", "Push to talk")
    } else {
        tr(host, "panel.mode.voice", "Voice activation")
    };
    vec![
        format!("{}: {mode}", tr(host, "panel.activation", "Activation")),
        format!(
            "{}: {}",
            tr(host, "panel.microphone", "Microphone"),
            view.input
        ),
        format!(
            "{}: {}",
            tr(host, "panel.speakers", "Speakers"),
            view.output
        ),
        tr(host, "panel.done", "Done"),
    ]
}

fn ensure_widgets(p: &mut Panel, host: &dyn ClientHost, view: &View) {
    let labels = labels(host, view);
    if p.widgets
        .as_ref()
        .is_some_and(|(_, _, built)| *built == labels)
    {
        return;
    }
    let win = window(p.size);
    let mut widgets = Widgets::new();
    let mut actions = Vec::new();
    let row = |r: Row| ROWS.iter().position(|x| *x == r).unwrap_or(0);
    for (rect, label, action) in [
        (
            row_rect(win, row(Row::Activation)),
            &labels[0],
            Action::ToggleActivation,
        ),
        (
            row_rect(win, row(Row::Input)),
            &labels[1],
            Action::NextInput,
        ),
        (
            row_rect(win, row(Row::Output)),
            &labels[2],
            Action::NextOutput,
        ),
        (done_rect(win), &labels[3], Action::Done),
    ] {
        actions.push((
            widgets.add_button(Button::new(rect, Text::literal(label.as_str()))),
            action,
        ));
    }
    p.widgets = Some((widgets, actions, labels));
}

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

fn draw_slider(draw: &mut dyn DrawContext, rect: [f32; 4], label: &str, t: f32, hover: bool) {
    let track = if hover {
        "gui/sprites/widget/slider_highlighted"
    } else {
        "gui/sprites/widget/slider"
    };
    draw.gui_nine_slice(track, rect, 0xFFFF_FFFF);
    let hx = rect[0] + (t * (rect[2] - HANDLE)).floor();
    let handle = if hover {
        "gui/sprites/widget/slider_handle_highlighted"
    } else {
        "gui/sprites/widget/slider_handle"
    };
    draw.gui_nine_slice(handle, [hx, rect[1], HANDLE, rect[3]], 0xFFFF_FFFF);
    let width = draw.text_width(label);
    draw.text(
        label,
        [rect[0] + (rect[2] - width) / 2.0, rect[1] + 6.0],
        0xFFFF_FFFF,
        true,
    );
}

/// The live microphone level, -60 to 0 dB, with the threshold marked on it.
fn draw_meter(
    draw: &mut dyn DrawContext,
    rect: [f32; 4],
    level: f32,
    threshold: f32,
    sending: bool,
    push_to_talk: bool,
) {
    let [x, y, w, h] = rect;
    draw.fill([x, y + 4.0, w, h - 8.0], 0xFF20_2024);
    let t = fraction(f64::from(level), -60.0, 0.0);
    let colour = if sending { 0xFF55_DD55 } else { 0xFF88_8890 };
    draw.fill(
        [x + 1.0, y + 5.0, ((w - 2.0) * t).floor(), h - 10.0],
        colour,
    );
    if !push_to_talk {
        let tx = x + 1.0 + ((w - 2.0) * fraction(f64::from(threshold), -60.0, 0.0)).floor();
        draw.fill([tx, y + 2.0, 1.0, h - 4.0], 0xFFFF_DD44);
    }
}

pub fn draw(host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], view: &View) {
    let size = draw.size();
    let mut p = panel();
    if p.size != size {
        p.size = size;
        p.widgets = None;
    }
    ensure_widgets(&mut p, host, view);
    let win = window(size);
    draw_window(draw, win);
    let title = tr(host, "panel.title", "Navi's Voice Chat");
    draw.text(&title, [win[0] + PAD, win[1] + 10.0], 0xFF40_4040, false);
    let threshold = value_locked(&p, host, THRESHOLD);
    for (i, row) in ROWS.iter().enumerate() {
        let rect = row_rect(win, i);
        match row {
            Row::Meter => draw_meter(
                draw,
                rect,
                view.mic_level,
                threshold as f32,
                view.sending,
                view.push_to_talk,
            ),
            Row::Slider(key) => {
                let Some(s) = slider(key) else { continue };
                let v = value_locked(&p, host, s);
                let label = format!(
                    "{}: {}",
                    tr(host, &format!("setting.{key}"), key),
                    format(v, s.step)
                );
                let hover = p.dragging == Some(s.key) || inside(rect, mouse);
                draw_slider(draw, rect, &label, fraction(v, s.min, s.max), hover);
            }
            _ => {}
        }
    }
    // The connection status, bottom left.
    let colour = if view.status_good {
        0xFF20_7020
    } else {
        0xFF70_4040
    };
    draw.text(
        &view.status,
        [win[0] + PAD, win[1] + H - PAD - 14.0],
        colour,
        false,
    );
    if let Some((widgets, _, _)) = p.widgets.as_mut() {
        let _ = widgets.draw(draw, host, mouse);
    }
}

fn value_locked(p: &Panel, host: &dyn ClientHost, s: Slider) -> f64 {
    match p.dragged {
        Some((key, v)) if key == s.key => v,
        _ => host
            .setting_f64(s.key)
            .filter(|v| v.is_finite())
            .unwrap_or(s.default),
    }
}

fn slider_at(p: &Panel, at: [f32; 2]) -> Option<(Slider, [f32; 4])> {
    let win = window(p.size);
    ROWS.iter().enumerate().find_map(|(i, row)| match row {
        Row::Slider(key) if inside(row_rect(win, i), at) => {
            slider(key).map(|s| (s, row_rect(win, i)))
        }
        _ => None,
    })
}

/// A press; the action a button press asks for, and whether the panel took the press.
pub fn mouse_pressed(
    host: &dyn ClientHost,
    at: [f32; 2],
    button: i32,
    modifiers: u32,
) -> (Option<Action>, bool) {
    let mut p = panel();
    if button == 0
        && let Some((s, rect)) = slider_at(&p, at)
    {
        p.dragging = Some(s.key);
        p.dragged = Some((s.key, slider_value(rect, at[0], s)));
        return (None, true);
    }
    let Some((widgets, actions, _)) = p.widgets.as_mut() else {
        return (None, false);
    };
    let outcome = widgets.mouse_pressed(host, at, button, modifiers);
    let action = match outcome {
        Outcome::Pressed(id) => actions.iter().find(|(w, _)| *w == id).map(|(_, a)| *a),
        _ => None,
    };
    (action, outcome.handled())
}

pub fn mouse_dragged(host: &dyn ClientHost, at: [f32; 2], button: i32) -> bool {
    let mut p = panel();
    if let Some(key) = p.dragging {
        let win = window(p.size);
        if let (Some(s), Some(i)) = (
            slider(key),
            ROWS.iter().position(|r| *r == Row::Slider(key)),
        ) {
            p.dragged = Some((key, slider_value(row_rect(win, i), at[0], s)));
        }
        return true;
    }
    p.widgets
        .as_mut()
        .is_some_and(|(w, _, _)| w.mouse_dragged(host, at, button).handled())
}

/// A release: a dragged slider's value is returned to be saved.
pub fn mouse_released(button: i32) -> (Option<(&'static str, f64)>, bool) {
    let mut p = panel();
    if p.dragging.take().is_some() {
        return (p.dragged.take(), true);
    }
    let taken = p
        .widgets
        .as_mut()
        .is_some_and(|(w, _, _)| w.mouse_released(button).handled());
    (None, taken)
}

/// The wheel over a slider moves it a step; returns the new value to save.
pub fn mouse_scrolled(
    host: &dyn ClientHost,
    at: [f32; 2],
    scroll: f64,
) -> Option<(&'static str, f64)> {
    let p = panel();
    let (s, _) = slider_at(&p, at)?;
    let now = value_locked(&p, host, s);
    Some((s.key, (now + scroll.signum() * s.step).clamp(s.min, s.max)))
}

/// Forget the buttons so labels are rebuilt.
pub fn invalidate() {
    panel().widgets = None;
}

pub fn closed() -> Option<(&'static str, f64)> {
    let mut p = panel();
    p.open = false;
    p.close_requested = false;
    p.widgets = None;
    p.dragging = None;
    p.dragged.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fits_its_rows_and_buttons() {
        let win = window([480.0, 270.0]);
        let last = row_rect(win, ROWS.len() - 1);
        let done = done_rect(win);
        assert!(last[1] + last[3] < done[1]);
        assert!(done[1] + done[3] <= win[1] + H);
        assert!(win[0] >= 0.0 && win[1] >= 0.0);
    }

    #[test]
    fn sliders_and_formatting() {
        let rect = [0.0, 0.0, 108.0, 20.0];
        assert_eq!(slider_value(rect, 4.0, THRESHOLD), -60.0);
        assert_eq!(slider_value(rect, 104.0, THRESHOLD), 0.0);
        assert_eq!(slider_value(rect, 54.0, THRESHOLD), -30.0);
        assert_eq!(format(1.0, 0.05), "1.00");
        assert_eq!(format(-40.4, 1.0), "-40");
    }
}
