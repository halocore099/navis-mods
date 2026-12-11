//! Navi's Camera: six camera tools for the client.
//!
//! * **Zoom**: hold the zoom key (C) to zoom in; scroll while holding it to change how far. The
//!   view eases in and the mouse turns slower to match.
//! * **Camera distance**: in third person, hold the distance key (Left Alt) and scroll to move the
//!   camera in or out, up to the "Max camera distance" setting (8 blocks unless raised).
//! * **Detached camera** (off until allowed in the settings): the detach key (V) freezes the
//!   camera where it is while you keep playing; press again to come back.
//! * **Two custom perspectives** (F6, F7): a camera placed around your eyes by distance, height,
//!   side, yaw and pitch sliders, kept out of walls. Scroll with the distance key to move it.
//! * **Cinematic camera** (F8): the game's smooth turning, with its own mouse sensitivity.
//! * **Movement smoothing**: a slider that eases the camera's position, from off to heavy.
//!
//! It only moves the picture and the mouse's turning speed: no network, no files, no mixins.

mod maths;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use mod_api::{
    CalculatePlayerTurnEvent, CameraDistanceEvent, CameraPoseEvent, CameraType,
    CameraTypeCycleEvent, ClientHost, ClientTickPreEvent, ComputeFovEvent, Flow, Hooks,
    KeyRegistration, MouseScrollingEvent, Registrar, RegistrationContext, RenderGuiPostEvent,
    SettingSpec,
};

use crate::maths::{
    Perspective, ZOOM_MAX, ZOOM_MIN, distance_after_scroll, ease_alpha, lerp3, pull_back,
    sensitivity_for, zoom_after_scroll,
};

const MOD_ID: &str = "navis_camera";

// Keys, by their id within this mod.
const KEY_ZOOM: &str = "zoom";
const KEY_DISTANCE: &str = "distance";
const KEY_DETACH: &str = "detach";
const KEY_PERSPECTIVE: [&str; 2] = ["perspective_1", "perspective_2"];
const KEY_CINEMATIC: &str = "cinematic";

// Settings.
const S_ZOOM: &str = "zoom_level";
const S_ZOOM_SMOOTH: &str = "zoom_smooth";
const S_DISTANCE: &str = "third_person_distance";
const S_MAX_DISTANCE: &str = "max_distance";
const S_ALLOW_DETACH: &str = "allow_detach";
const S_CINEMATIC_SENSITIVITY: &str = "cinematic_sensitivity";
const S_SMOOTHING: &str = "smoothing";
/// Per perspective: `p1_distance`, `p2_height`, ...
const PERSPECTIVE_FIELDS: [&str; 5] = ["distance", "height", "side", "yaw", "pitch"];

/// Gap kept between a custom camera and a wall, in blocks.
const WALL_MARGIN: f64 = 0.25;
/// How far apart the points tested along a custom camera's way out are, in blocks.
const MARCH_STEP: f64 = 0.1;
/// How long a scroll's readout stays on screen, in seconds.
const READOUT_SECS: f64 = 1.2;
/// How much of the zoom gap stays each 60th of a second while easing.
const ZOOM_EASE: f64 = 0.7;

/// What the camera did last frame and which tools are on.
struct State {
    last_frame: Option<Instant>,
    /// The zoom drawn now (1 is none), easing toward the wanted one.
    zoom: f64,
    /// The pose the picture was drawn from last frame, after this mod moved it.
    shown: Option<([f64; 3], f32, f32)>,
    /// The frozen pose while the camera is detached.
    detached: Option<([f64; 3], f32, f32)>,
    /// The custom perspective in use, 0 or 1.
    perspective: Option<usize>,
    /// The camera type to go back to when the detached camera and the perspective are both off.
    previous_type: Option<CameraType>,
    /// The eased camera position for movement smoothing.
    smoothed: Option<[f64; 3]>,
    cinematic: bool,
    /// A short line shown above the hotbar, and when it was set.
    readout: Option<(String, Instant)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    last_frame: None,
    zoom: 1.0,
    shown: None,
    detached: None,
    perspective: None,
    previous_type: None,
    smoothed: None,
    cinematic: false,
    readout: None,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// This mod's line `key`, English when the language has none, `%s` filled from `arg`.
fn tr(host: &dyn ClientHost, key: &str, english: &str, arg: &str) -> String {
    host.translate(&format!("{MOD_ID}.{key}"))
        .unwrap_or_else(|| english.to_string())
        .replace("%s", arg)
}

fn number(host: &dyn ClientHost, key: &str, default: f64) -> f64 {
    host.setting_f64(key)
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn max_distance(host: &dyn ClientHost) -> f64 {
    number(host, S_MAX_DISTANCE, 8.0)
}

/// Custom perspective `index` as its settings describe it, its distance capped like the rest.
fn perspective(host: &dyn ClientHost, index: usize) -> Perspective {
    let defaults = DEFAULTS[index];
    let get = |field: usize| {
        number(
            host,
            &perspective_key(index, PERSPECTIVE_FIELDS[field]),
            defaults[field],
        )
    };
    Perspective {
        distance: get(0).min(max_distance(host)),
        height: get(1),
        side: get(2),
        yaw: get(3) as f32,
        pitch: get(4) as f32,
    }
}

fn perspective_key(index: usize, field: &str) -> String {
    format!("p{}_{field}", index + 1)
}

/// The perspectives' defaults, in `PERSPECTIVE_FIELDS` order: over the right shoulder, and a
/// portrait from the front.
const DEFAULTS: [[f64; 5]; 2] = [[3.0, 0.25, 1.0, 0.0, 0.0], [3.0, 0.0, 0.0, 180.0, 10.0]];

fn is_third_person(camera: CameraType) -> bool {
    !matches!(camera, CameraType::FirstPerson)
}

/// Switch to a third-person camera for a mode that draws the player, remembering what to go back to.
fn enter_mode(host: &dyn ClientHost, state: &mut State) {
    if state.previous_type.is_none() {
        state.previous_type = Some(host.camera_type());
    }
    host.set_camera_type(CameraType::ThirdPersonBack);
}

/// Go back to the camera type from before, once no mode needs third person.
fn leave_mode(host: &dyn ClientHost, state: &mut State) {
    if state.detached.is_none()
        && state.perspective.is_none()
        && let Some(previous) = state.previous_type.take()
    {
        host.set_camera_type(previous);
    }
}

fn show(state: &mut State, text: String) {
    state.readout = Some((text, Instant::now()));
}

fn register_key(r: &mut dyn Registrar, id: &str, key: &str) {
    r.register_key_mapping(KeyRegistration::new(id, key).label(&format!("{MOD_ID}.key.{id}")));
}

fn range(r: &mut dyn Registrar, key: &str, (min, max, step, default): (f64, f64, f64, f64)) {
    let _ = r.register_setting(
        SettingSpec::range(
            key,
            format!("{MOD_ID}.setting.{key}"),
            min,
            max,
            step,
            default,
        )
        .tooltip(format!("{MOD_ID}.setting.{key}.tooltip")),
    );
}

fn toggle(r: &mut dyn Registrar, key: &str, default: bool) {
    let _ = r.register_setting(
        SettingSpec::toggle(key, format!("{MOD_ID}.setting.{key}"), default)
            .tooltip(format!("{MOD_ID}.setting.{key}.tooltip")),
    );
}

#[derive(Default)]
struct NavisCamera;

#[mod_api::horizon_mod]
impl Hooks for NavisCamera {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        register_key(r, KEY_ZOOM, "key.keyboard.c");
        register_key(r, KEY_DISTANCE, "key.keyboard.left.alt");
        register_key(r, KEY_DETACH, "key.keyboard.v");
        register_key(r, KEY_PERSPECTIVE[0], "key.keyboard.f6");
        register_key(r, KEY_PERSPECTIVE[1], "key.keyboard.f7");
        register_key(r, KEY_CINEMATIC, "key.keyboard.f8");

        range(r, S_ZOOM, (ZOOM_MIN, ZOOM_MAX, 0.1, 4.0));
        toggle(r, S_ZOOM_SMOOTH, true);
        range(r, S_DISTANCE, (1.0, 100.0, 0.5, 4.0));
        range(r, S_MAX_DISTANCE, (4.0, 100.0, 1.0, 8.0));
        toggle(r, S_ALLOW_DETACH, false);
        range(r, S_CINEMATIC_SENSITIVITY, (0.05, 1.0, 0.05, 0.3));
        range(r, S_SMOOTHING, (0.0, 0.95, 0.05, 0.0));
        let bounds = [
            (1.0, 100.0, 0.5),
            (-2.0, 4.0, 0.25),
            (-4.0, 4.0, 0.25),
            (-180.0, 180.0, 15.0),
            (-60.0, 60.0, 5.0),
        ];
        for (index, defaults) in DEFAULTS.iter().enumerate() {
            for (field, (min, max, step)) in bounds.iter().enumerate() {
                let key = perspective_key(index, PERSPECTIVE_FIELDS[field]);
                range(r, &key, (*min, *max, *step, defaults[field]));
            }
        }
        log::info!("Navi's Camera loaded");
    }

    /// Toggles: detach, the two perspectives, the cinematic camera.
    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        let mut state = state();
        if host.local_player().is_none() {
            // Out of a world: nothing carries over.
            state.detached = None;
            state.perspective = None;
            state.previous_type = None;
            state.smoothed = None;
            return;
        }
        while host.consume_click(MOD_ID, KEY_DETACH) {
            if state.detached.is_some() {
                state.detached = None;
                leave_mode(host, &mut state);
                let text = tr(host, "readout.attached", "Camera back", "");
                show(&mut state, text);
            } else if host.setting_bool(S_ALLOW_DETACH).unwrap_or(false) {
                if let Some(pose) = state.shown {
                    state.detached = Some(pose);
                    enter_mode(host, &mut state);
                    let text = tr(host, "readout.detached", "Camera detached", "");
                    show(&mut state, text);
                }
            } else {
                let text = tr(
                    host,
                    "readout.detach_off",
                    "Detached camera is off in the settings",
                    "",
                );
                show(&mut state, text);
            }
        }
        for (index, key) in KEY_PERSPECTIVE.iter().enumerate() {
            while host.consume_click(MOD_ID, key) {
                if state.perspective == Some(index) {
                    state.perspective = None;
                    leave_mode(host, &mut state);
                } else {
                    state.perspective = Some(index);
                    enter_mode(host, &mut state);
                    let text = tr(
                        host,
                        "readout.perspective",
                        "Perspective %s",
                        &(index + 1).to_string(),
                    );
                    show(&mut state, text);
                }
            }
        }
        while host.consume_click(MOD_ID, KEY_CINEMATIC) {
            state.cinematic = !state.cinematic;
            let text = if state.cinematic {
                tr(host, "readout.cinematic_on", "Cinematic camera on", "")
            } else {
                tr(host, "readout.cinematic_off", "Cinematic camera off", "")
            };
            show(&mut state, text);
        }
    }

    /// F5 leaves a custom perspective first, back to the camera from before it.
    fn camera_type_cycle(&self, host: &mut dyn ClientHost, event: &mut CameraTypeCycleEvent<'_>) {
        let mut state = state();
        if state.perspective.take().is_some()
            && state.detached.is_none()
            && let Some(previous) = state.previous_type.take()
        {
            *event.next = previous;
        }
        let _ = host;
    }

    /// Scroll with the zoom key to zoom, with the distance key to move a third-person camera.
    fn mouse_scrolling(&self, host: &mut dyn ClientHost, event: &mut MouseScrollingEvent) -> Flow {
        let steps = event.accumulated[1];
        if steps == 0 || !host.playing() {
            return Flow::Continue;
        }
        let mut state = state();
        if host.is_down(MOD_ID, KEY_ZOOM) {
            let zoom = zoom_after_scroll(number(host, S_ZOOM, 4.0), steps);
            host.set_setting(MOD_ID, S_ZOOM, &format!("{:.1}", maths::snap(zoom, 0.1)));
            let text = tr(host, "readout.zoom", "Zoom %s×", &format!("{zoom:.1}"));
            show(&mut state, text);
            return Flow::Cancel;
        }
        if host.is_down(MOD_ID, KEY_DISTANCE) && state.detached.is_none() {
            let max = max_distance(host);
            let key = match state.perspective {
                Some(index) => perspective_key(index, "distance"),
                None if is_third_person(host.camera_type()) => S_DISTANCE.to_string(),
                None => return Flow::Continue,
            };
            let now = number(host, &key, 4.0).min(max);
            let distance = distance_after_scroll(now, steps, max);
            host.set_setting(MOD_ID, &key, &format!("{:.1}", maths::snap(distance, 0.5)));
            let text = tr(
                host,
                "readout.distance",
                "Camera distance %s",
                &format!("{distance:.1}"),
            );
            show(&mut state, text);
            return Flow::Cancel;
        }
        Flow::Continue
    }

    /// The third-person distance; 0 while this mod places the camera itself, so the game hands
    /// `camera_pose` the eyes.
    fn camera_distance(&self, host: &dyn ClientHost, event: &mut CameraDistanceEvent<'_>) {
        let state = state();
        if state.detached.is_some() || state.perspective.is_some() {
            event.distance = 0.0;
            return;
        }
        // The game's 4 blocks, scaled by the player's size and mount; keep that scale.
        let scale = f64::from(event.distance) / 4.0;
        let wanted = number(host, S_DISTANCE, 4.0).min(max_distance(host));
        event.distance = (wanted * scale) as f32;
    }

    /// Where the picture is drawn from: detached, a custom perspective, then smoothing.
    fn camera_pose(&self, host: &dyn ClientHost, event: &mut CameraPoseEvent<'_>) {
        let mut state = state();
        let now = Instant::now();
        let dt = state
            .last_frame
            .map_or(0.0, |last| now.duration_since(last).as_secs_f64())
            .min(0.25);
        state.last_frame = Some(now);

        // Zoom eases once a frame; `compute_fov` applies it.
        let wanted = if host.playing() && host.is_down(MOD_ID, KEY_ZOOM) {
            number(host, S_ZOOM, 4.0)
        } else {
            1.0
        };
        let alpha = if host.setting_bool(S_ZOOM_SMOOTH).unwrap_or(true) {
            ease_alpha(ZOOM_EASE, dt)
        } else {
            1.0
        };
        state.zoom += (wanted - state.zoom) * alpha;
        if (state.zoom - wanted).abs() < 0.001 {
            state.zoom = wanted;
        }

        if let Some((position, yaw, pitch)) = state.detached {
            *event.position = position;
            event.yaw = yaw;
            event.pitch = pitch;
            state.smoothed = Some(position);
            state.shown = Some((position, yaw, pitch));
            return;
        }

        let mut target = *event.position;
        if let Some(index) = state.perspective {
            // The game drew at distance 0: this is the eyes, looking where the player looks.
            let eye = *event.position;
            let p = perspective(host, index);
            let (yaw, pitch) = p.angles(event.yaw, event.pitch);
            let wanted = p.target(eye, event.yaw, event.pitch);
            target = clear_path(host, eye, wanted);
            event.yaw = yaw;
            event.pitch = pitch;
        }

        let retention = number(host, S_SMOOTHING, 0.0);
        let position = match state.smoothed {
            Some(previous) if retention > 0.0 => lerp3(previous, target, ease_alpha(retention, dt)),
            _ => target,
        };
        state.smoothed = Some(position);
        *event.position = position;
        state.shown = Some((position, event.yaw, event.pitch));
    }

    fn compute_fov(&self, _host: &dyn ClientHost, event: &mut ComputeFovEvent) {
        let zoom = state().zoom;
        if zoom > 1.0 {
            event.degrees = (f64::from(event.degrees) / zoom).max(1.0) as f32;
        }
    }

    /// Slower turning while zoomed, and the cinematic camera's own sensitivity.
    fn calculate_player_turn(&self, host: &dyn ClientHost, event: &mut CalculatePlayerTurnEvent) {
        let state = state();
        if state.cinematic {
            event.cinematic_camera_enabled = true;
            event.mouse_sensitivity = number(host, S_CINEMATIC_SENSITIVITY, 0.3);
        }
        if state.zoom > 1.0 {
            event.mouse_sensitivity = sensitivity_for(event.mouse_sensitivity, state.zoom);
        }
    }

    /// The scroll readout, above the hotbar.
    fn render_gui_post(&self, _host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>) {
        let mut state = state();
        let Some((text, since)) = state.readout.as_ref() else {
            return;
        };
        let age = since.elapsed().as_secs_f64();
        if age > READOUT_SECS {
            state.readout = None;
            return;
        }
        // Fade over the last third.
        let fade = ((READOUT_SECS - age) / (READOUT_SECS / 3.0)).min(1.0);
        let alpha = ((fade * 255.0) as u32).max(8);
        let [w, h] = event.draw.size();
        let width = event.draw.text_width(text);
        let at = [(w - width) / 2.0, h - 72.0];
        event.draw.text(text, at, (alpha << 24) | 0x00FF_FFFF, true);
    }
}

/// `to`, or where the way from `from` to `to` first meets a block's collision box, a little short
/// of it: marched in short steps, each block's boxes asked once.
fn clear_path(host: &dyn ClientHost, from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    let mut boxes: HashMap<[i32; 3], Vec<[f64; 6]>> = HashMap::new();
    for point in maths::march(from, to, MARCH_STEP) {
        let block = point.map(|c| c.floor() as i32);
        let shapes = boxes
            .entry(block)
            .or_insert_with(|| host.block_collision(block));
        let local = [
            point[0] - f64::from(block[0]),
            point[1] - f64::from(block[1]),
            point[2] - f64::from(block[2]),
        ];
        if shapes.iter().any(|b| maths::inside(b, local, WALL_MARGIN)) {
            return pull_back(from, point, WALL_MARGIN);
        }
    }
    to
}
