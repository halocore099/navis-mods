//! The voice panel: a vanilla-style window over the running game (a mod screen) with three
//! tabs.
//!
//! * **Voice**: activation mode and the noise filter, a live microphone meter with the
//!   voice-activation threshold on it, gain and volume sliders, the microphone and speakers.
//! * **Players**: the players in voice range (or everyone), searchable, each with their head,
//!   distance, a volume slider and a mute button.
//! * **Groups**: the server's groups, searchable, each with a lock when it has a password, its
//!   type (hover it for what the type means) and its members' heads. Creating a group and
//!   typing a group's password happen on pages of their own; in a group, the page shows its
//!   members.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use mod_api::client::widgets::{Button, Outcome, TextField, WidgetId, Widgets};
use mod_api::{ClientHost, DrawContext, Text};

use crate::buf::Uuid;
use crate::heads;
use crate::proto::{GROUP_NAME_MAX, GROUP_PASSWORD_MAX, GroupKind};

/// The window's size, in GUI pixels: fits a 480 by 270 GUI (the largest GUI scale at 1080p).
pub const W: f32 = 330.0;
pub const H: f32 = 252.0;
const PAD: f32 = 8.0;
const ROW: f32 = 20.0;
const ROW_STEP: f32 = 22.0;
/// Where the tab buttons are, and where each page's rows start.
const TABS_TOP: f32 = 8.0;
const ROWS_TOP: f32 = 34.0;
const HANDLE: f32 = 8.0;
/// Rows above the bottom line (status and Done).
const ROWS: usize = 8;
const INNER: f32 = W - 2.0 * PAD;
/// List rows under a page's top row (search, title).
const LIST_ROWS: usize = ROWS - 1;
const LINE: f32 = 10.0;

/// A slider for a setting: its key, range and step.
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
/// One player's volume: 0 to 200 %.
pub const PLAYER_VOLUME: Slider = Slider {
    key: "player_volume",
    min: 0.0,
    max: 2.0,
    step: 0.05,
    default: 1.0,
};

pub fn slider(key: &str) -> Option<Slider> {
    [THRESHOLD, MIC_GAIN, VOLUME]
        .into_iter()
        .find(|s| s.key == key)
}

/// The Voice tab's rows, top to bottom.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Toggles,
    Slider(&'static str),
    Meter,
    Input,
    Output,
}

const VOICE_ROWS: [Row; 7] = [
    Row::Toggles,
    Row::Slider("threshold"),
    Row::Meter,
    Row::Slider("mic_gain"),
    Row::Slider("volume"),
    Row::Input,
    Row::Output,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Voice,
    Players,
    Groups,
}

const TABS: [Tab; 3] = [Tab::Voice, Tab::Players, Tab::Groups];

/// Which page the Groups tab shows when not in a group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GroupPage {
    List,
    Create,
    /// Typing the password of this group.
    Join(Uuid),
}

/// The text fields, each kept across rebuilds of the buttons.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Field {
    PlayerSearch,
    GroupSearch,
    Name,
    Password,
    JoinPassword,
}

impl Field {
    fn max_len(self) -> usize {
        match self {
            Field::PlayerSearch | Field::GroupSearch => 16,
            Field::Name => GROUP_NAME_MAX,
            Field::Password | Field::JoinPassword => GROUP_PASSWORD_MAX,
        }
    }
}

/// The window on a GUI `size`: centred, on whole pixels.
pub fn window(size: [f32; 2]) -> [f32; 4] {
    [
        ((size[0] - W) / 2.0).floor().max(0.0),
        ((size[1] - H) / 2.0).floor().max(0.0),
        W,
        H,
    ]
}

fn row_rect(win: [f32; 4], row: usize) -> [f32; 4] {
    [
        win[0] + PAD,
        win[1] + ROWS_TOP + row as f32 * ROW_STEP,
        INNER,
        ROW,
    ]
}

/// Part of row `row`: `x` from the row's left and `w` wide.
fn cell(win: [f32; 4], row: usize, x: f32, w: f32) -> [f32; 4] {
    let r = row_rect(win, row);
    [r[0] + x, r[1], w, r[3]]
}

fn tab_rect(win: [f32; 4], i: usize) -> [f32; 4] {
    let w = ((INNER - 8.0) / 3.0).floor();
    [
        win[0] + PAD + i as f32 * (w + 4.0),
        win[1] + TABS_TOP,
        w,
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

/// What a slider moves: a setting, or one player's volume.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Setting(&'static str),
    Player(Uuid),
}

/// What a button asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Tab(Tab),
    ToggleActivation,
    ToggleDenoise,
    NextInput,
    NextOutput,
    Done,
    MutePlayer(Uuid),
    /// Nearby players only, or everyone.
    TogglePlayersShown,
    /// The Join button of a group in the list: straight in, or to its password page.
    JoinGroup(Uuid),
    /// Join with the password typed on the password page.
    JoinWithPassword(Uuid),
    LeaveGroup,
    OpenCreate,
    SetKind(GroupKind),
    CreateGroup,
    Back,
}

/// A player on the Players tab.
#[derive(Clone, PartialEq)]
pub struct PlayerRow {
    pub uuid: Uuid,
    pub name: String,
    pub volume: f64,
    pub muted: bool,
    /// Has voice chat on and connected.
    pub has_voice: bool,
    pub talking: bool,
    /// Blocks away, when the player is loaded here.
    pub distance: Option<f64>,
}

/// A group member, as the Groups tab shows them.
#[derive(Clone, PartialEq)]
pub struct Member {
    pub uuid: Uuid,
    pub name: String,
    pub talking: bool,
}

/// A group on the Groups tab.
#[derive(Clone, PartialEq)]
pub struct GroupRow {
    pub id: Uuid,
    pub name: String,
    pub has_password: bool,
    pub kind: GroupKind,
    pub members: Vec<Member>,
}

/// What the panel shows that the mod knows: filled in by the caller each frame.
pub struct View {
    pub push_to_talk: bool,
    pub denoise: bool,
    pub input: String,
    pub output: String,
    pub mic_level: f32,
    pub sending: bool,
    pub status: String,
    pub status_good: bool,
    pub on_voice: bool,
    /// How far voices carry on this server, in blocks.
    pub range: f64,
    pub players: Vec<PlayerRow>,
    pub groups_enabled: bool,
    pub groups: Vec<GroupRow>,
    pub my_group: Option<GroupRow>,
}

/// The buttons as built: the toolkit, what each does, the text fields, and the signature they
/// were built for (rebuilt when it changes).
struct Built {
    widgets: Widgets,
    actions: Vec<(WidgetId, Action)>,
    fields: Vec<(WidgetId, Field)>,
    signature: String,
}

pub struct Panel {
    pub open: bool,
    pub close_requested: bool,
    pub tab: Tab,
    pub group_page: GroupPage,
    /// Players tab: everyone, rather than the players in voice range.
    pub everyone: bool,
    /// The first row shown of the open list.
    scroll: usize,
    pub kind: GroupKind,
    dragging: Option<(Target, [f32; 4])>,
    /// A slider value being dragged, saved when let go.
    pub dragged: Option<(Target, f64)>,
    fields: BTreeMap<Field, String>,
    focus: Option<Field>,
    built: Option<Built>,
    size: [f32; 2],
    /// The open list as last drawn (players or groups), for presses and the wheel.
    listed: Vec<Uuid>,
}

static PANEL: Mutex<Panel> = Mutex::new(Panel {
    open: false,
    close_requested: false,
    tab: Tab::Voice,
    group_page: GroupPage::List,
    everyone: false,
    scroll: 0,
    kind: GroupKind::Normal,
    dragging: None,
    dragged: None,
    fields: BTreeMap::new(),
    focus: None,
    built: None,
    size: [0.0, 0.0],
    listed: Vec::new(),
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
    if let Some((Target::Setting(key), v)) = PANEL.try_lock().ok().and_then(|p| p.dragged)
        && key == s.key
    {
        return v;
    }
    setting(host, s)
}

fn setting(host: &dyn ClientHost, s: Slider) -> f64 {
    host.setting_f64(s.key)
        .filter(|v| v.is_finite())
        .unwrap_or(s.default)
}

/// A player's volume while its slider is being dragged.
pub fn player_volume_dragged(uuid: Uuid) -> Option<f64> {
    match PANEL.try_lock().ok().and_then(|p| p.dragged) {
        Some((Target::Player(u), v)) if u == uuid => Some(v),
        _ => None,
    }
}

pub fn kind_name(host: &dyn ClientHost, kind: GroupKind) -> String {
    match kind {
        GroupKind::Normal => tr(host, "group.kind.normal", "Normal"),
        GroupKind::Open => tr(host, "group.kind.open", "Open"),
        GroupKind::Isolated => tr(host, "group.kind.isolated", "Isolated"),
    }
}

/// What a group type means, in a sentence or two.
fn kind_help(host: &dyn ClientHost, kind: GroupKind) -> String {
    match kind {
        GroupKind::Normal => tr(
            host,
            "group.kind.normal.help",
            "Members hear each other wherever they are. Players nearby who are not in the \
             group can't hear the members, but members still hear them.",
        ),
        GroupKind::Open => tr(
            host,
            "group.kind.open.help",
            "Members hear each other wherever they are, and players nearby still hear \
             members and are heard by them, as without a group.",
        ),
        GroupKind::Isolated => tr(
            host,
            "group.kind.isolated.help",
            "Members hear only each other. Nobody outside the group hears them, and they \
             hear nobody else.",
        ),
    }
}

fn kind_colour(kind: GroupKind) -> u32 {
    match kind {
        GroupKind::Normal => 0xFF30_5090,
        GroupKind::Open => 0xFF20_7830,
        GroupKind::Isolated => 0xFF90_3030,
    }
}

/// One button to build: where, its label, what it does, and whether it is active.
struct Spec {
    rect: [f32; 4],
    label: String,
    action: Action,
    active: bool,
}

impl Spec {
    fn new(rect: [f32; 4], label: String, action: Action) -> Self {
        Self {
            rect,
            label,
            action,
            active: true,
        }
    }
}

fn on_off(host: &dyn ClientHost, on: bool) -> String {
    if on {
        tr(host, "panel.on", "On")
    } else {
        tr(host, "panel.off", "Off")
    }
}

/// The list rows shown now, `rows` at a time: `scroll` clamped to the list.
fn shown(len: usize, scroll: usize, rows: usize) -> std::ops::Range<usize> {
    let first = scroll.min(len.saturating_sub(rows));
    first..len.min(first + rows)
}

/// Whether `name` matches what was typed in a search field.
fn matches(name: &str, search: &str) -> bool {
    let search = search.trim();
    search.is_empty() || name.to_lowercase().contains(&search.to_lowercase())
}

/// The Players tab's list: in range (closest first) or everyone (by name), matching the
/// search.
fn listed_players<'a>(p: &Panel, view: &'a View) -> Vec<&'a PlayerRow> {
    let search = p.field(Field::PlayerSearch);
    let mut players: Vec<&PlayerRow> = view
        .players
        .iter()
        .filter(|r| matches(&r.name, search))
        .filter(|r| p.everyone || r.distance.is_some_and(|d| d <= view.range))
        .collect();
    if !p.everyone {
        players.sort_by(|a, b| {
            a.distance
                .unwrap_or(f64::MAX)
                .total_cmp(&b.distance.unwrap_or(f64::MAX))
        });
    }
    players
}

/// The Groups tab's list, matching the search.
fn listed_groups<'a>(p: &Panel, view: &'a View) -> Vec<&'a GroupRow> {
    let search = p.field(Field::GroupSearch);
    view.groups
        .iter()
        .filter(|g| matches(&g.name, search))
        .collect()
}

impl Panel {
    fn field(&self, f: Field) -> &str {
        self.fields.get(&f).map_or("", String::as_str)
    }
}

// Players tab columns, from the row's left.
const P_NAME_W: f32 = 128.0;
const P_DIST_RIGHT: f32 = 160.0;
const P_SLIDER_X: f32 = 164.0;
const P_SLIDER_W: f32 = 92.0;
const P_MUTE_X: f32 = 260.0;
// Groups list columns.
const G_NAME_X: f32 = 12.0;
const G_KIND_X: f32 = 120.0;
const G_HEADS_X: f32 = 170.0;
const G_JOIN_X: f32 = 264.0;
/// Room for this many heads in a group's row; more show as "+N".
const G_HEADS: usize = 6;

/// Buttons and text fields of the open page.
fn specs(p: &Panel, host: &dyn ClientHost, view: &View) -> (Vec<Spec>, Vec<([f32; 4], Field)>) {
    let win = window(p.size);
    let mut out = Vec::new();
    let mut fields = Vec::new();
    for (i, tab) in TABS.iter().enumerate() {
        let label = match tab {
            Tab::Voice => tr(host, "tab.voice", "Voice"),
            Tab::Players => tr(host, "tab.players", "Players"),
            Tab::Groups => tr(host, "tab.groups", "Groups"),
        };
        let mut s = Spec::new(tab_rect(win, i), label, Action::Tab(*tab));
        s.active = p.tab != *tab;
        out.push(s);
    }
    out.push(Spec::new(
        done_rect(win),
        tr(host, "panel.done", "Done"),
        Action::Done,
    ));
    match p.tab {
        Tab::Voice => {
            let mode = if view.push_to_talk {
                tr(host, "panel.mode.ptt", "Push to talk")
            } else {
                tr(host, "panel.mode.voice", "Voice activation")
            };
            let half = ((INNER - 4.0) / 2.0).floor();
            out.push(Spec::new(
                cell(win, 0, 0.0, half),
                mode,
                Action::ToggleActivation,
            ));
            out.push(Spec::new(
                cell(win, 0, half + 4.0, INNER - half - 4.0),
                format!(
                    "{}: {}",
                    tr(host, "panel.denoise", "Noise filter"),
                    on_off(host, view.denoise)
                ),
                Action::ToggleDenoise,
            ));
            let row = |r: Row| VOICE_ROWS.iter().position(|x| *x == r).unwrap_or(0);
            out.push(Spec::new(
                row_rect(win, row(Row::Input)),
                format!(
                    "{}: {}",
                    tr(host, "panel.microphone", "Microphone"),
                    view.input
                ),
                Action::NextInput,
            ));
            out.push(Spec::new(
                row_rect(win, row(Row::Output)),
                format!(
                    "{}: {}",
                    tr(host, "panel.speakers", "Speakers"),
                    view.output
                ),
                Action::NextOutput,
            ));
        }
        Tab::Players => {
            fields.push((cell(win, 0, 0.0, 200.0), Field::PlayerSearch));
            let label = if p.everyone {
                tr(host, "panel.shown.everyone", "Showing: everyone")
            } else {
                tr(host, "panel.shown.nearby", "Showing: nearby")
            };
            out.push(Spec::new(
                cell(win, 0, 204.0, INNER - 204.0),
                label,
                Action::TogglePlayersShown,
            ));
            let players = listed_players(p, view);
            for (row, i) in shown(players.len(), p.scroll, LIST_ROWS).enumerate() {
                let player = players[i];
                let label = if player.muted {
                    tr(host, "panel.unmute", "Unmute")
                } else {
                    tr(host, "panel.mute", "Mute")
                };
                out.push(Spec::new(
                    cell(win, row + 1, P_MUTE_X, INNER - P_MUTE_X),
                    label,
                    Action::MutePlayer(player.uuid),
                ));
            }
        }
        Tab::Groups if !view.on_voice || !view.groups_enabled => {}
        Tab::Groups if view.my_group.is_some() => out.push(Spec::new(
            cell(win, 0, INNER - 70.0, 70.0),
            tr(host, "group.leave", "Leave group"),
            Action::LeaveGroup,
        )),
        Tab::Groups => match p.group_page {
            GroupPage::List => {
                fields.push((cell(win, 0, 0.0, 200.0), Field::GroupSearch));
                out.push(Spec::new(
                    cell(win, 0, 204.0, INNER - 204.0),
                    tr(host, "group.new", "Create group..."),
                    Action::OpenCreate,
                ));
                let groups = listed_groups(p, view);
                for (row, i) in shown(groups.len(), p.scroll, LIST_ROWS).enumerate() {
                    out.push(Spec::new(
                        cell(win, row + 1, G_JOIN_X, INNER - G_JOIN_X),
                        tr(host, "group.join", "Join"),
                        Action::JoinGroup(groups[i].id),
                    ));
                }
            }
            GroupPage::Create => {
                out.push(Spec::new(
                    cell(win, 0, INNER - 60.0, 60.0),
                    tr(host, "panel.back", "Back"),
                    Action::Back,
                ));
                fields.push((row_rect(win, 1), Field::Name));
                fields.push((row_rect(win, 2), Field::Password));
                let w = ((INNER - 8.0) / 3.0).floor();
                for (i, kind) in GroupKind::ALL.iter().enumerate() {
                    let mut s = Spec::new(
                        cell(win, 3, i as f32 * (w + 4.0), w),
                        kind_name(host, *kind),
                        Action::SetKind(*kind),
                    );
                    s.active = p.kind != *kind;
                    out.push(s);
                }
                let mut s = Spec::new(
                    cell(win, ROWS - 1, INNER - 110.0, 110.0),
                    tr(host, "group.create", "Create"),
                    Action::CreateGroup,
                );
                s.active = !p.field(Field::Name).trim().is_empty();
                out.push(s);
            }
            GroupPage::Join(id) => {
                out.push(Spec::new(
                    cell(win, 0, INNER - 60.0, 60.0),
                    tr(host, "panel.back", "Back"),
                    Action::Back,
                ));
                fields.push((cell(win, 1, 0.0, INNER - 114.0), Field::JoinPassword));
                let mut s = Spec::new(
                    cell(win, 1, INNER - 110.0, 110.0),
                    tr(host, "group.join", "Join"),
                    Action::JoinWithPassword(id),
                );
                s.active = !p.field(Field::JoinPassword).is_empty();
                out.push(s);
            }
        },
    }
    (out, fields)
}

fn ensure_built(p: &mut Panel, host: &dyn ClientHost, view: &View) {
    let (specs, fields) = specs(p, host, view);
    let signature = format!(
        "{:?}|{:?}",
        specs
            .iter()
            .map(|s| (s.rect.map(|v| v as i32), &s.label, s.action, s.active))
            .collect::<Vec<_>>(),
        fields
            .iter()
            .map(|(r, f)| (r.map(|v| v as i32), f))
            .collect::<Vec<_>>()
    );
    if p.built.as_ref().is_some_and(|b| b.signature == signature) {
        return;
    }
    // Keep what was typed, and which field had the keyboard.
    save_fields(p);
    let mut widgets = Widgets::new();
    let mut field_ids = Vec::new();
    for (rect, f) in &fields {
        let mut field = TextField::new(*rect, f.max_len());
        field.set_value(p.field(*f));
        field.message = placeholder(host, *f);
        field_ids.push((widgets.add_text_field(field), *f));
    }
    if let Some(focus) = p.focus
        && let Some((id, _)) = field_ids.iter().find(|(_, f)| *f == focus)
    {
        widgets.set_focus(host, Some(*id));
    }
    let mut actions = Vec::new();
    for s in specs {
        let mut button = Button::new(s.rect, Text::literal(s.label.as_str()));
        button.active = s.active;
        actions.push((widgets.add_button(button), s.action));
    }
    p.built = Some(Built {
        widgets,
        actions,
        fields: field_ids,
        signature,
    });
}

/// What an empty field shows.
fn placeholder(host: &dyn ClientHost, f: Field) -> String {
    match f {
        Field::PlayerSearch => tr(host, "panel.search_players", "Search players"),
        Field::GroupSearch => tr(host, "panel.search_groups", "Search groups"),
        Field::Name => tr(host, "panel.group_name", "Group name"),
        Field::Password => tr(host, "panel.password", "Password (empty: anyone can join)"),
        Field::JoinPassword => tr(host, "panel.join_password", "Password"),
    }
}

/// Copy the text fields' text and focus out of the built widgets.
fn save_fields(p: &mut Panel) {
    let Some(b) = p.built.as_ref() else {
        return;
    };
    for (id, f) in &b.fields {
        if let Some(field) = b.widgets.text_field(*id) {
            p.fields.insert(*f, field.value().to_string());
        }
    }
    let focused = b.widgets.focused();
    p.focus = b
        .fields
        .iter()
        .find(|(id, _)| Some(*id) == focused)
        .map(|(_, f)| *f);
}

/// The text of field `f`.
pub fn field(f: Field) -> String {
    let mut p = panel();
    save_fields(&mut p);
    p.field(f).to_string()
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

/// Text cut with "..." to fit `width`.
fn fit(draw: &dyn DrawContext, text: &str, width: f32) -> String {
    if draw.text_width(text) <= width {
        return text.to_string();
    }
    let mut out: String = text.to_string();
    while !out.is_empty() && draw.text_width(&format!("{out}...")) > width {
        out.pop();
    }
    format!("{out}...")
}

/// `text` broken into lines no wider than `width`, at spaces.
fn wrap(draw: &dyn DrawContext, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if draw.text_width(&candidate) > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
            line = word.to_string();
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

const DARK: u32 = 0xFF40_4040;
const GREY: u32 = 0xFF80_8080;
const TALKING: u32 = 0xFF20_8020;

/// A padlock, 7 by 9 pixels, drawn with fills: original pixel art.
fn draw_lock(draw: &mut dyn DrawContext, [x, y]: [f32; 2]) {
    let metal = 0xFF60_6060;
    let body = 0xFFC8_A030;
    draw.fill([x + 2.0, y, 3.0, 1.0], metal);
    draw.fill([x + 1.0, y + 1.0, 1.0, 3.0], metal);
    draw.fill([x + 5.0, y + 1.0, 1.0, 3.0], metal);
    draw.fill([x, y + 4.0, 7.0, 5.0], body);
    draw.fill([x + 3.0, y + 5.0, 1.0, 2.0], 0xFF30_2000);
}

/// A player line: head, then name, greyed without voice and green while talking.
fn draw_player(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    at: [f32; 2],
    uuid: Uuid,
    name: &str,
    colour: u32,
    width: f32,
) {
    heads::draw(host, draw, uuid, name, [at[0], at[1] - 2.0]);
    let name = fit(draw, name, width - heads::SIZE - 4.0);
    draw.text(&name, [at[0] + heads::SIZE + 3.0, at[1]], colour, false);
}

/// A note across row `row` of a page, wrapped.
fn note(draw: &mut dyn DrawContext, win: [f32; 4], row: usize, text: &str) {
    let r = row_rect(win, row);
    for (i, line) in wrap(draw, text, INNER - 20.0).iter().enumerate() {
        let w = draw.text_width(line);
        let at = [r[0] + (r[2] - w) / 2.0, r[1] + 6.0 + i as f32 * LINE];
        draw.text(line, at, DARK, false);
    }
}

/// A paragraph from `at`, wrapped to `width`.
fn paragraph(draw: &mut dyn DrawContext, at: [f32; 2], width: f32, text: &str, colour: u32) {
    for (i, line) in wrap(draw, text, width).iter().enumerate() {
        draw.text(line, [at[0], at[1] + i as f32 * LINE], colour, false);
    }
}

pub fn draw(host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], view: &View) {
    let size = draw.size();
    let mut p = panel();
    if p.size != size {
        p.size = size;
        p.built = None;
    }
    // The open list, as drawn this frame, for the presses and the wheel.
    let listed: Vec<Uuid> = match p.tab {
        Tab::Players => listed_players(&p, view).iter().map(|r| r.uuid).collect(),
        Tab::Groups => listed_groups(&p, view).iter().map(|g| g.id).collect(),
        Tab::Voice => Vec::new(),
    };
    p.listed = listed;
    // A group page whose group is gone goes back to the list.
    if let GroupPage::Join(id) = p.group_page
        && !view.groups.iter().any(|g| g.id == id)
    {
        p.group_page = GroupPage::List;
    }
    ensure_built(&mut p, host, view);
    let win = window(size);
    draw_window(draw, win);
    let mut tooltip = None;
    match p.tab {
        Tab::Voice => draw_voice(&p, host, draw, win, mouse, view),
        Tab::Players => draw_players(&p, host, draw, win, mouse, view),
        Tab::Groups => tooltip = draw_groups(&p, host, draw, win, mouse, view),
    }
    // The connection status, bottom left.
    let colour = if view.status_good {
        0xFF20_7020
    } else {
        0xFF70_4040
    };
    let status = fit(draw, &view.status, W - 3.0 * PAD - 80.0);
    draw.text(
        &status,
        [win[0] + PAD, win[1] + H - PAD - 14.0],
        colour,
        false,
    );
    if let Some(b) = p.built.as_mut() {
        // An empty field shows what it is for.
        for (id, f) in &b.fields {
            if let Some(field) = b.widgets.text_field_mut(*id) {
                field.suggestion = field.value().is_empty().then(|| placeholder(host, *f));
            }
        }
        let _ = b.widgets.draw(draw, host, mouse);
    }
    if let Some(lines) = tooltip {
        let lines: Vec<Text> = lines.iter().map(|l| Text::literal(l.as_str())).collect();
        let _ = draw.gui_tooltip(&lines, mouse);
    }
}

fn draw_voice(
    p: &Panel,
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    win: [f32; 4],
    mouse: [f32; 2],
    view: &View,
) {
    let threshold = value_locked(p, host, THRESHOLD);
    for (i, row) in VOICE_ROWS.iter().enumerate() {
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
                let v = value_locked(p, host, s);
                let label = format!(
                    "{}: {}",
                    tr(host, &format!("setting.{key}"), key),
                    format(v, s.step)
                );
                let hover = p.dragging.is_some_and(|(t, _)| t == Target::Setting(s.key))
                    || inside(rect, mouse);
                draw_slider(draw, rect, &label, fraction(v, s.min, s.max), hover);
            }
            _ => {}
        }
    }
}

/// The volume slider of the Players list's row `row`.
fn player_slider_rect(win: [f32; 4], row: usize) -> [f32; 4] {
    cell(win, row + 1, P_SLIDER_X, P_SLIDER_W)
}

fn draw_players(
    p: &Panel,
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    win: [f32; 4],
    mouse: [f32; 2],
    view: &View,
) {
    let players = listed_players(p, view);
    if players.is_empty() {
        let text = if !view.on_voice {
            tr(host, "panel.not_on_voice", "Not on a voice chat server")
        } else if !p.field(Field::PlayerSearch).trim().is_empty() {
            tr(host, "panel.no_match", "Nobody matches the search")
        } else if p.everyone {
            tr(host, "panel.no_players", "Nobody else is on voice chat")
        } else {
            tr(
                host,
                "panel.nobody_near",
                "Nobody on voice chat is in range. Show everyone to see the whole server.",
            )
        };
        note(draw, win, 2, &text);
        return;
    }
    for (row, i) in shown(players.len(), p.scroll, LIST_ROWS).enumerate() {
        let player = players[i];
        let r = row_rect(win, row + 1);
        let colour = if player.talking {
            TALKING
        } else if player.has_voice {
            DARK
        } else {
            GREY
        };
        draw_player(
            host,
            draw,
            [r[0], r[1] + 6.0],
            player.uuid,
            &player.name,
            colour,
            P_NAME_W,
        );
        if let Some(d) = player.distance {
            let text = format!("{d:.0}m");
            let x = r[0] + P_DIST_RIGHT - draw.text_width(&text);
            draw.text(&text, [x, r[1] + 6.0], GREY, false);
        }
        let rect = player_slider_rect(win, row);
        let v = match p.dragged {
            Some((Target::Player(u), v)) if u == player.uuid => v,
            _ => player.volume,
        };
        let label = format!("{:.0}%", v * 100.0);
        let hover = p
            .dragging
            .is_some_and(|(t, _)| t == Target::Player(player.uuid))
            || inside(rect, mouse);
        draw_slider(
            draw,
            rect,
            &label,
            fraction(v, PLAYER_VOLUME.min, PLAYER_VOLUME.max),
            hover,
        );
    }
    scroll_marks(draw, win, players.len(), p.scroll);
}

/// Small marks at the right edge when a list goes on above or below.
fn scroll_marks(draw: &mut dyn DrawContext, win: [f32; 4], len: usize, scroll: usize) {
    if len <= LIST_ROWS {
        return;
    }
    let range = shown(len, scroll, LIST_ROWS);
    let x = win[0] + W - 6.0;
    if range.start > 0 {
        let y = row_rect(win, 1)[1];
        draw.fill([x, y, 3.0, 3.0], DARK);
    }
    if range.end < len {
        let y = row_rect(win, ROWS - 1)[1] + ROW - 3.0;
        draw.fill([x, y, 3.0, 3.0], DARK);
    }
}

/// Heads of `members` in a row from `at`, at most `max` (then "+N").
fn draw_heads(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    at: [f32; 2],
    members: &[Member],
    max: usize,
) {
    let step = heads::SIZE + 1.0;
    for (i, m) in members.iter().take(max).enumerate() {
        let x = at[0] + i as f32 * step;
        if m.talking {
            draw.fill([x - 1.0, at[1] - 1.0, step + 1.0, step + 1.0], 0xFF55_DD55);
        }
        heads::draw(host, draw, m.uuid, &m.name, [x, at[1]]);
    }
    if members.len() > max {
        let more = format!("+{}", members.len() - max);
        draw.text(
            &more,
            [at[0] + max as f32 * step + 1.0, at[1] + 1.0],
            GREY,
            false,
        );
    }
}

/// Draws the Groups tab; answers a tooltip to show (a group type's meaning).
fn draw_groups(
    p: &Panel,
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    win: [f32; 4],
    mouse: [f32; 2],
    view: &View,
) -> Option<Vec<String>> {
    if !view.on_voice {
        let text = tr(host, "panel.not_on_voice", "Not on a voice chat server");
        note(draw, win, 2, &text);
        return None;
    }
    if !view.groups_enabled {
        let text = tr(host, "group.disabled", "This server has groups turned off");
        note(draw, win, 2, &text);
        return None;
    }
    if let Some(group) = &view.my_group {
        draw_my_group(host, draw, win, group);
        return None;
    }
    match p.group_page {
        GroupPage::List => draw_group_list(p, host, draw, win, mouse, view),
        GroupPage::Create => {
            let r = row_rect(win, 0);
            let title = tr(host, "group.create_title", "Create a group");
            draw.text(&title, [r[0], r[1] + 6.0], DARK, false);
            let r = row_rect(win, 4);
            let help = format!("{}: {}", kind_name(host, p.kind), kind_help(host, p.kind));
            paragraph(draw, [r[0], r[1] + 2.0], INNER, &help, kind_colour(p.kind));
            let r = row_rect(win, ROWS - 1);
            let hint = tr(host, "group.create_hint", "You join it right away.");
            draw.text(&hint, [r[0], r[1] + 6.0], GREY, false);
            None
        }
        GroupPage::Join(id) => {
            let group = view.groups.iter().find(|g| g.id == id)?;
            let r = row_rect(win, 0);
            draw_lock(draw, [r[0], r[1] + 5.0]);
            let title = format!("{} {}", tr(host, "group.join", "Join"), group.name);
            let title = fit(draw, &title, INNER - 80.0);
            draw.text(&title, [r[0] + G_NAME_X, r[1] + 6.0], DARK, false);
            let r = row_rect(win, 2);
            let ask = tr(
                host,
                "group.password_needed",
                "This group has a password. Ask a member for it.",
            );
            paragraph(draw, [r[0], r[1] + 2.0], INNER, &ask, DARK);
            let r = row_rect(win, 3);
            let help = format!(
                "{}: {}",
                kind_name(host, group.kind),
                kind_help(host, group.kind)
            );
            paragraph(
                draw,
                [r[0], r[1] + 6.0],
                INNER,
                &help,
                kind_colour(group.kind),
            );
            let r = row_rect(win, 5);
            draw_heads(host, draw, [r[0], r[1] + 4.0], &group.members, 20);
            None
        }
    }
}

fn draw_group_list(
    p: &Panel,
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    win: [f32; 4],
    mouse: [f32; 2],
    view: &View,
) -> Option<Vec<String>> {
    let groups = listed_groups(p, view);
    if groups.is_empty() {
        let text = if view.groups.is_empty() {
            tr(
                host,
                "group.none",
                "No groups on this server yet. Make one with Create group.",
            )
        } else {
            tr(host, "group.no_match", "No group matches the search")
        };
        note(draw, win, 2, &text);
        return None;
    }
    let mut tooltip = None;
    for (row, i) in shown(groups.len(), p.scroll, LIST_ROWS).enumerate() {
        let g = groups[i];
        let r = row_rect(win, row + 1);
        if g.has_password {
            draw_lock(draw, [r[0] + 1.0, r[1] + 5.0]);
        }
        let name = fit(draw, &g.name, G_KIND_X - G_NAME_X - 4.0);
        draw.text(&name, [r[0] + G_NAME_X, r[1] + 6.0], DARK, false);
        let kind = kind_name(host, g.kind);
        let kind_at = [r[0] + G_KIND_X, r[1] + 6.0];
        draw.text(&kind, kind_at, kind_colour(g.kind), false);
        let kind_rect = [kind_at[0], r[1], draw.text_width(&kind), ROW];
        if inside(kind_rect, mouse) {
            let mut lines = vec![kind.clone()];
            lines.extend(wrap(draw, &kind_help(host, g.kind), 180.0));
            tooltip = Some(lines);
        }
        if g.members.is_empty() {
            let empty = tr(host, "group.empty", "empty");
            draw.text(&empty, [r[0] + G_HEADS_X, r[1] + 6.0], GREY, false);
        } else {
            draw_heads(
                host,
                draw,
                [r[0] + G_HEADS_X, r[1] + 4.0],
                &g.members,
                G_HEADS,
            );
        }
        let lock_rect = [r[0], r[1], 10.0, ROW];
        if g.has_password && inside(lock_rect, mouse) {
            tooltip = Some(vec![tr(host, "group.locked", "Needs a password to join")]);
        }
    }
    scroll_marks(draw, win, groups.len(), p.scroll);
    tooltip
}

/// The group this player is in: its type explained, then its members.
fn draw_my_group(host: &dyn ClientHost, draw: &mut dyn DrawContext, win: [f32; 4], g: &GroupRow) {
    let r = row_rect(win, 0);
    let mut x = r[0];
    if g.has_password {
        draw_lock(draw, [x, r[1] + 5.0]);
        x += G_NAME_X;
    }
    let title = fit(draw, &g.name, INNER - 80.0 - (x - r[0]));
    draw.text(&title, [x, r[1] + 6.0], DARK, false);
    let r = row_rect(win, 1);
    let help = format!("{}: {}", kind_name(host, g.kind), kind_help(host, g.kind));
    paragraph(draw, [r[0], r[1] + 2.0], INNER, &help, kind_colour(g.kind));
    // Members in two columns from row 3.
    let col = (INNER / 2.0).floor();
    let rows = ROWS - 3;
    for (i, m) in g.members.iter().take(rows * 2).enumerate() {
        let r = row_rect(win, 3 + i % rows);
        let x = r[0] + (i / rows) as f32 * col;
        let colour = if m.talking { TALKING } else { DARK };
        draw_player(
            host,
            draw,
            [x, r[1] + 6.0],
            m.uuid,
            &m.name,
            colour,
            col - 4.0,
        );
    }
    if g.members.len() > rows * 2 {
        let more = format!("+{}", g.members.len() - rows * 2);
        let r = row_rect(win, ROWS - 1);
        let x = r[0] + INNER - draw.text_width(&more);
        draw.text(&more, [x, r[1] + 6.0], GREY, false);
    }
}

fn value_locked(p: &Panel, host: &dyn ClientHost, s: Slider) -> f64 {
    match p.dragged {
        Some((Target::Setting(key), v)) if key == s.key => v,
        _ => setting(host, s),
    }
}

/// The slider under `at`: what it moves, where it is, and its range.
fn slider_at(p: &Panel, at: [f32; 2]) -> Option<(Target, [f32; 4], Slider)> {
    let win = window(p.size);
    match p.tab {
        Tab::Voice => VOICE_ROWS
            .iter()
            .enumerate()
            .find_map(|(i, row)| match row {
                Row::Slider(key) if inside(row_rect(win, i), at) => {
                    slider(key).map(|s| (Target::Setting(s.key), row_rect(win, i), s))
                }
                _ => None,
            }),
        Tab::Players => shown(p.listed.len(), p.scroll, LIST_ROWS)
            .enumerate()
            .find_map(|(row, i)| {
                let rect = player_slider_rect(win, row);
                inside(rect, at).then_some((Target::Player(p.listed[i]), rect, PLAYER_VOLUME))
            }),
        Tab::Groups => None,
    }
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
        && let Some((target, rect, s)) = slider_at(&p, at)
    {
        p.dragging = Some((target, rect));
        p.dragged = Some((target, slider_value(rect, at[0], s)));
        return (None, true);
    }
    let Some(b) = p.built.as_mut() else {
        return (None, false);
    };
    let outcome = b.widgets.mouse_pressed(host, at, button, modifiers);
    let action = match outcome {
        Outcome::Pressed(id) => b.actions.iter().find(|(w, _)| *w == id).map(|(_, a)| *a),
        _ => None,
    };
    save_fields(&mut p);
    (action, outcome.handled())
}

pub fn mouse_dragged(host: &dyn ClientHost, at: [f32; 2], button: i32) -> bool {
    let mut p = panel();
    if let Some((target, rect)) = p.dragging {
        let s = match target {
            Target::Setting(key) => slider(key),
            Target::Player(_) => Some(PLAYER_VOLUME),
        };
        if let Some(s) = s {
            p.dragged = Some((target, slider_value(rect, at[0], s)));
        }
        return true;
    }
    p.built
        .as_mut()
        .is_some_and(|b| b.widgets.mouse_dragged(host, at, button).handled())
}

/// A release: a dragged slider's value is returned to be saved.
pub fn mouse_released(button: i32) -> (Option<(Target, f64)>, bool) {
    let mut p = panel();
    if p.dragging.take().is_some() {
        return (p.dragged.take(), true);
    }
    let taken = p
        .built
        .as_mut()
        .is_some_and(|b| b.widgets.mouse_released(button).handled());
    (None, taken)
}

/// The wheel: over a slider it moves it a step (the new value is returned to be saved),
/// elsewhere in the window it scrolls the open list.
pub fn mouse_scrolled(
    host: &dyn ClientHost,
    player_volume: impl Fn(Uuid) -> f64,
    at: [f32; 2],
    scroll: f64,
) -> Option<(Target, f64)> {
    let mut p = panel();
    if let Some((target, _, s)) = slider_at(&p, at) {
        let now = match target {
            Target::Setting(_) => value_locked(&p, host, s),
            Target::Player(u) => player_volume(u),
        };
        return Some((target, (now + scroll.signum() * s.step).clamp(s.min, s.max)));
    }
    if p.tab != Tab::Voice && inside(window(p.size), at) {
        let max = p.listed.len().saturating_sub(LIST_ROWS);
        p.scroll = if scroll > 0.0 {
            p.scroll.min(max).saturating_sub(1)
        } else {
            (p.scroll + 1).min(max)
        };
        p.built = None;
    }
    None
}

/// Whether a text field has the keyboard, so keys type rather than act.
pub fn typing() -> bool {
    let p = panel();
    p.built.as_ref().is_some_and(|b| {
        b.widgets
            .focused()
            .is_some_and(|id| b.fields.iter().any(|(f, _)| *f == id))
    })
}

/// A key while the panel is open; the action it asks for (Enter in a field submits its page),
/// and whether it was taken.
pub fn key_pressed(host: &dyn ClientHost, key: &str, modifiers: u32) -> (Option<Action>, bool) {
    let mut p = panel();
    let page = p.group_page;
    let Some(b) = p.built.as_mut() else {
        return (None, false);
    };
    let outcome = b.widgets.key_pressed(host, key, modifiers);
    let action = match outcome {
        Outcome::Submitted(id) => match b.fields.iter().find(|(w, _)| *w == id).map(|(_, f)| *f) {
            Some(Field::Name | Field::Password) => Some(Action::CreateGroup),
            Some(Field::JoinPassword) => match page {
                GroupPage::Join(group) => Some(Action::JoinWithPassword(group)),
                _ => None,
            },
            _ => None,
        },
        Outcome::Pressed(id) => b.actions.iter().find(|(w, _)| *w == id).map(|(_, a)| *a),
        _ => None,
    };
    save_fields(&mut p);
    if matches!(outcome, Outcome::Changed(_)) {
        p.scroll = 0;
    }
    (action, outcome.handled())
}

pub fn char_typed(host: &dyn ClientHost, c: char) -> bool {
    let mut p = panel();
    let Some(b) = p.built.as_mut() else {
        return false;
    };
    let taken = b.widgets.char_typed(host, c).handled();
    save_fields(&mut p);
    if taken {
        p.scroll = 0;
    }
    taken
}

/// Switch tabs.
pub fn show(tab: Tab) {
    let mut p = panel();
    save_fields(&mut p);
    p.tab = tab;
    p.scroll = 0;
    p.focus = None;
    p.built = None;
}

/// Go to a page of the Groups tab, with the keyboard on its first field.
pub fn group_page(page: GroupPage) {
    let mut p = panel();
    save_fields(&mut p);
    p.group_page = page;
    p.scroll = 0;
    p.focus = match page {
        GroupPage::List => None,
        GroupPage::Create => Some(Field::Name),
        GroupPage::Join(_) => Some(Field::JoinPassword),
    };
    if matches!(page, GroupPage::Join(_)) {
        p.fields.remove(&Field::JoinPassword);
    }
    p.built = None;
}

/// After joining or making a group: forget the passwords and names typed, back to the list.
pub fn joined() {
    let mut p = panel();
    for f in [Field::Name, Field::Password, Field::JoinPassword] {
        p.fields.remove(&f);
    }
    p.group_page = GroupPage::List;
    p.focus = None;
    p.built = None;
}

pub fn toggle_everyone() {
    let mut p = panel();
    p.everyone = !p.everyone;
    p.scroll = 0;
}

pub fn set_kind(kind: GroupKind) {
    panel().kind = kind;
}

/// Forget the buttons so they are rebuilt.
pub fn invalidate() {
    let mut p = panel();
    save_fields(&mut p);
    p.built = None;
}

pub fn closed() -> Option<(Target, f64)> {
    let mut p = panel();
    save_fields(&mut p);
    p.open = false;
    p.close_requested = false;
    p.built = None;
    p.dragging = None;
    p.focus = None;
    // Passwords are not kept once the panel closes.
    p.fields.remove(&Field::Password);
    p.fields.remove(&Field::JoinPassword);
    p.dragged.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fits_its_rows_and_buttons() {
        // The smallest GUI at 1080p, scale 4.
        let win = window([480.0, 270.0]);
        let last = row_rect(win, ROWS - 1);
        let done = done_rect(win);
        assert!(last[1] + last[3] <= done[1] + ROW);
        assert!(done[1] + done[3] <= win[1] + H);
        assert!(win[0] >= 0.0 && win[1] >= 0.0 && win[1] + H <= 270.0);
        assert!(VOICE_ROWS.len() <= ROWS);
        let tab = tab_rect(win, 2);
        assert!(tab[0] + tab[2] <= win[0] + W - PAD);
        assert!(tab[1] + tab[3] <= row_rect(win, 0)[1]);
        // Players: name, distance, slider and mute side by side.
        const { assert!(P_NAME_W <= P_DIST_RIGHT && P_DIST_RIGHT < P_SLIDER_X) };
        const { assert!(P_SLIDER_X + P_SLIDER_W < P_MUTE_X && P_MUTE_X < INNER) };
        // Groups: heads end before the Join button.
        // Six heads and a "+N" after them.
        assert!(G_HEADS_X + G_HEADS as f32 * (heads::SIZE + 1.0) + 14.0 <= G_JOIN_X);
    }

    #[test]
    fn the_last_row_sits_left_of_done() {
        // The Create button shares the bottom row's height band only when it ends left of Done.
        let win = window([480.0, 270.0]);
        let last = row_rect(win, ROWS - 1);
        let done = done_rect(win);
        assert!(last[1] + last[3] <= done[1] || last[1] >= done[1] + done[3]);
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

    #[test]
    fn lists_scroll_and_search() {
        assert_eq!(shown(3, 0, 7), 0..3);
        assert_eq!(shown(10, 0, 7), 0..7);
        assert_eq!(shown(10, 2, 7), 2..9);
        assert_eq!(shown(10, 9, 7), 3..10);
        assert!(matches("Navitank", "navi"));
        assert!(matches("Navitank", "  "));
        assert!(!matches("Steve", "navi"));
    }
}
