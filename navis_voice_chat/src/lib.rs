//! Navi's Voice Chat: proximity voice chat for Horizon that works with Simple Voice Chat
//! servers (protocol versions 20 and 21: Simple Voice Chat 2.6 and 2.7).
//!
//! * Joins the server's voice chat over the game connection, then talks to its voice server
//!   over encrypted UDP, as that protocol describes. No code of Simple Voice Chat is used.
//! * Push to talk (Z) or voice activation, mute (M), deafen (N), a settings panel (J).
//! * Nearby players' voices come from where they stand: left/right and fading with distance.
//! * Sound devices are opened by the mod itself, with the audio crate and version the game
//!   uses; nothing of the game is patched, so it keeps working across Horizon builds.

mod audio;
mod buf;
mod engine;
mod mix;
mod panel;
mod proto;
mod udp;

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mod_api::{
    ClientHost, ClientPacketEvent, ClientTickPreEvent, ConfigPath, EntityRef, Flow, Hooks, Host,
    Identifier, KeyRegistration, Registrar, RegistrationContext, RenderGuiPostEvent,
    ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent, ScreenMouseButtonReleasedPreEvent,
    ScreenMouseDraggedPreEvent, ScreenMouseScrolledPreEvent, ScreenRenderPostEvent,
    ServerboundPlayPacket, SettingSpec,
};

use crate::audio::Audio;
use crate::buf::Uuid;
use crate::engine::{Control, Session, Shared};
use crate::proto::{PlayerState, Secret, Version};
use crate::udp::SoundKind;

const MOD_ID: &str = "navis_voice_chat";

const KEY_PTT: &str = "push_to_talk";
const KEY_WHISPER: &str = "whisper";
const KEY_MUTE: &str = "mute";
const KEY_DEAFEN: &str = "deafen";
const KEY_PANEL: &str = "panel";

const S_ACTIVATION: &str = "activation";
const S_HUD: &str = "hud";

/// How long to wait for a 2.7 server's secret before asking as a 2.6 client.
const ASK_OLDER_AFTER: Duration = Duration::from_secs(3);
/// How long to wait for any answer before deciding the server has no voice chat.
const GIVE_UP_AFTER: Duration = Duration::from_secs(8);
/// A voice not heard for this long is forgotten.
const SPEAKER_TIMEOUT: Duration = Duration::from_secs(10);
/// A player's eyes above their feet, where their voice comes from.
const EYE_HEIGHT: f64 = 1.62;

/// Where the handshake with the server stands.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Join {
    /// Nothing asked yet on this server.
    Idle,
    /// Asked for a secret: when, and which version was asked last.
    Asked {
        at: Instant,
        version: Version,
        older_asked: bool,
    },
    /// The voice connection is open.
    Joined,
    /// The server didn't answer: it has no voice chat.
    NoVoice,
}

struct Client {
    /// The server this state belongs to.
    server: Option<String>,
    join: Join,
    secret: Option<Secret>,
    shared: Option<Arc<Shared>>,
    session: Option<Session>,
    audio: Option<Audio>,
    /// A microphone test while the panel is open without a voice connection.
    test_audio: Option<(Arc<Shared>, Audio)>,
    states: BTreeMap<Uuid, PlayerState>,
    muted: bool,
    deafened: bool,
    /// The own state the server last heard: muted, disabled.
    sent_state: Option<(bool, bool)>,
    input_device: Option<String>,
    output_device: Option<String>,
    devices_loaded: bool,
}

static CLIENT: Mutex<Client> = Mutex::new(Client {
    server: None,
    join: Join::Idle,
    secret: None,
    shared: None,
    session: None,
    audio: None,
    test_audio: None,
    states: BTreeMap::new(),
    muted: false,
    deafened: false,
    sent_state: None,
    input_device: None,
    output_device: None,
    devices_loaded: false,
});

fn client() -> MutexGuard<'static, Client> {
    CLIENT.lock().unwrap_or_else(|p| p.into_inner())
}

fn tr(host: &dyn ClientHost, key: &str, english: &str) -> String {
    host.translate(&format!("{MOD_ID}.{key}"))
        .unwrap_or_else(|| english.to_string())
}

/// Send `data` on plugin channel `channel`.
fn send_payload(host: &mut dyn ClientHost, channel: &str, data: &[u8]) {
    let Ok(id) = Identifier::parse("minecraft:custom_payload") else {
        return;
    };
    let body = proto::custom_payload_body(channel, data);
    if let Err(e) = host.send_packet(ServerboundPlayPacket::new(id, body)) {
        log::warn!("Navi's Voice Chat: could not send {channel}: {e:?}");
    }
}

fn register_payloads(host: &mut dyn ClientHost) {
    let Ok(id) = Identifier::parse("minecraft:custom_payload") else {
        return;
    };
    let body = proto::custom_payload_body("minecraft:register", &proto::register_payload());
    let _ = host.send_packet(ServerboundPlayPacket::new(id, body));
}

/// The player's choices, read from the settings (and the panel's slider being dragged).
fn control(host: &dyn ClientHost, c: &Client, ptt_held: bool, whisper_held: bool) -> Control {
    Control {
        push_to_talk: host.setting_choice(S_ACTIVATION).unwrap_or(0) == 0,
        ptt_held,
        whisper_held,
        threshold_db: panel::value(host, panel::THRESHOLD) as f32,
        mic_gain: panel::value(host, panel::MIC_GAIN) as f32,
        volume: panel::value(host, panel::VOLUME) as f32,
        muted: c.muted,
        deafened: c.deafened,
        codec: c.secret.as_ref().map_or(proto::Codec::Voip, |s| s.codec),
        input_device: c.input_device.clone(),
        output_device: c.output_device.clone(),
    }
}

const DEVICES_FILE: &str = "devices.txt";

fn load_devices(host: &dyn ClientHost, c: &mut Client) {
    if c.devices_loaded {
        return;
    }
    c.devices_loaded = true;
    let Ok(path) = ConfigPath::new(DEVICES_FILE) else {
        return;
    };
    let Ok(bytes) = host.data_files().read(&path) else {
        return;
    };
    for line in String::from_utf8_lossy(&bytes).lines() {
        match line.split_once('=') {
            Some(("input", name)) if !name.is_empty() => c.input_device = Some(name.to_string()),
            Some(("output", name)) if !name.is_empty() => c.output_device = Some(name.to_string()),
            _ => {}
        }
    }
}

fn save_devices(host: &dyn ClientHost, c: &Client) {
    let text = format!(
        "input={}\noutput={}\n",
        c.input_device.as_deref().unwrap_or(""),
        c.output_device.as_deref().unwrap_or("")
    );
    if let Ok(path) = ConfigPath::new(DEVICES_FILE) {
        let _ = host.data_files().write(&path, text.as_bytes());
    }
}

/// Close the voice connection and the devices.
fn stop(c: &mut Client) {
    if let Some(mut session) = c.session.take() {
        session.stop();
    }
    if let Some(mut audio) = c.audio.take() {
        audio.stop();
    }
    c.shared = None;
    c.secret = None;
    c.sent_state = None;
    c.states.clear();
    c.join = Join::Idle;
}

fn stop_test(c: &mut Client) {
    if let Some((shared, mut audio)) = c.test_audio.take() {
        shared.stop.store(true, Ordering::Relaxed);
        audio.stop();
    }
}

/// The secret arrived: open the voice connection and the devices.
fn joined(host: &mut dyn ClientHost, c: &mut Client, secret: Secret) {
    stop_test(c);
    let address = host
        .client_session()
        .client_server()
        .and_then(|s| s.address)
        .unwrap_or_default();
    let (vhost, port) =
        proto::voice_address(&secret.voice_host, &proto::game_host(&address), secret.port);
    log::info!(
        "Navi's Voice Chat: joining voice chat (protocol {}) at {vhost}:{port}",
        secret.version.number()
    );
    let shared = Shared::new(control(&*host, c, false, false));
    let session = Session::start(shared.clone(), secret.clone(), vhost, port);
    let audio = Audio::start(shared.clone(), session.mic.clone());
    c.shared = Some(shared);
    c.session = Some(session);
    c.audio = Some(audio);
    c.secret = Some(secret);
    c.join = Join::Joined;
    c.sent_state = None;
}

/// Keep the server told whether this player is muted or has voice off.
fn sync_state(host: &mut dyn ClientHost, c: &mut Client) {
    let Some(version) = c.secret.as_ref().map(|s| s.version) else {
        return;
    };
    let state = (c.muted, c.deafened);
    if c.sent_state == Some(state) {
        return;
    }
    let (channel, data) = proto::own_state(version, c.muted, c.deafened);
    send_payload(host, channel, &data);
    c.sent_state = Some(state);
}

/// Where each voice comes from, as left/right gain, from where its sender stands now.
fn place_voices(host: &dyn ClientHost, shared: &Shared, range: f64) {
    let Some(me) = host.local_player() else {
        return;
    };
    let me = EntityRef::from(me);
    let as_host: &dyn Host = host;
    let (Some(feet), Some([yaw, _])) = (me.position(as_host), me.rotation(as_host)) else {
        return;
    };
    let listener = [feet[0], feet[1] + EYE_HEIGHT, feet[2]];
    let mut speakers = shared.speakers();
    speakers.retain(|_, s| !s.jitter.is_empty() || s.last_heard.elapsed() < SPEAKER_TIMEOUT);
    for speaker in speakers.values_mut() {
        speaker.gain = match speaker.kind {
            SoundKind::Group => (1.0, 1.0),
            SoundKind::Location { at, distance } => {
                mix::spatial_gain(listener, yaw, at, f64::from(distance).max(1.0))
            }
            SoundKind::Player { distance, .. } => {
                let range = if distance > 0.0 {
                    f64::from(distance)
                } else {
                    range
                };
                match host
                    .player(speaker.sender)
                    .and_then(|p| EntityRef::from(p).position(as_host))
                {
                    Some(at) => {
                        mix::spatial_gain(listener, yaw, [at[0], at[1] + EYE_HEIGHT, at[2]], range)
                    }
                    // Not loaded here (too far, or out of sight): heard from straight ahead.
                    None => (0.7, 0.7),
                }
            }
        };
    }
}

fn is_panel(host: &dyn ClientHost) -> bool {
    host.mod_screen() == Some(MOD_ID)
}

#[derive(Default)]
struct NavisVoiceChat;

#[mod_api::horizon_mod]
impl Hooks for NavisVoiceChat {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for (id, key) in [
            (KEY_PTT, "key.keyboard.z"),
            (KEY_WHISPER, "key.keyboard.unknown"),
            (KEY_MUTE, "key.keyboard.m"),
            (KEY_DEAFEN, "key.keyboard.n"),
            (KEY_PANEL, "key.keyboard.j"),
        ] {
            r.register_key_mapping(
                KeyRegistration::new(id, key).label(&format!("{MOD_ID}.key.{id}")),
            );
        }
        let setting =
            |s: SettingSpec, key: &str| s.tooltip(format!("{MOD_ID}.setting.{key}.tooltip"));
        let _ = r.register_setting(setting(
            SettingSpec::choice(
                S_ACTIVATION,
                format!("{MOD_ID}.setting.{S_ACTIVATION}"),
                [
                    format!("{MOD_ID}.setting.{S_ACTIVATION}.ptt"),
                    format!("{MOD_ID}.setting.{S_ACTIVATION}.voice"),
                ],
                0,
            ),
            S_ACTIVATION,
        ));
        for s in [panel::THRESHOLD, panel::MIC_GAIN, panel::VOLUME] {
            let _ = r.register_setting(setting(
                SettingSpec::range(
                    s.key,
                    format!("{MOD_ID}.setting.{}", s.key),
                    s.min,
                    s.max,
                    s.step,
                    s.default,
                ),
                s.key,
            ));
        }
        let _ = r.register_setting(setting(
            SettingSpec::toggle(S_HUD, format!("{MOD_ID}.setting.{S_HUD}"), true),
            S_HUD,
        ));
        log::info!("Navi's Voice Chat loaded");
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        let mut c = client();
        load_devices(&*host, &mut c);

        // The panel: finish a requested close, notice Escape, open it on its key.
        if panel::panel().close_requested {
            host.mod_screen_close(MOD_ID);
        }
        let panel_open = is_panel(&*host);
        if panel::panel().open
            && !panel_open
            && let Some((key, v)) = panel::closed()
        {
            host.set_setting(MOD_ID, key, &v.to_string());
        }
        if !panel_open {
            stop_test(&mut c);
        }
        while host.consume_click(MOD_ID, KEY_PANEL) {
            if !is_panel(&*host) && host.mod_screen_open(MOD_ID) {
                panel::panel().open = true;
            }
        }

        // Which server, if any: voice runs only on another machine's server.
        let server = host
            .client_session()
            .client_server()
            .filter(|s| !s.integrated_local)
            .and_then(|s| s.address);
        if host.local_player().is_none() || server.is_none() || server != c.server {
            if c.server.is_some() || c.session.is_some() {
                stop(&mut c);
            }
            c.server = server.clone();
            if host.local_player().is_none() || server.is_none() {
                return;
            }
        }

        // Keys.
        while host.consume_click(MOD_ID, KEY_MUTE) {
            c.muted = !c.muted;
        }
        while host.consume_click(MOD_ID, KEY_DEAFEN) {
            c.deafened = !c.deafened;
        }
        let playing = host.playing();
        let ptt = playing && host.is_down(MOD_ID, KEY_PTT);
        let whisper = playing && host.is_down(MOD_ID, KEY_WHISPER);

        // The handshake.
        let now = Instant::now();
        match c.join {
            Join::Idle => {
                register_payloads(host);
                send_payload(
                    host,
                    "voicechat:request_secret",
                    &proto::request_secret(Version::V21),
                );
                c.join = Join::Asked {
                    at: now,
                    version: Version::V21,
                    older_asked: false,
                };
            }
            Join::Asked {
                at,
                older_asked: false,
                ..
            } if now.duration_since(at) >= ASK_OLDER_AFTER => {
                send_payload(
                    host,
                    "voicechat:request_secret",
                    &proto::request_secret(Version::V20),
                );
                c.join = Join::Asked {
                    at,
                    version: Version::V20,
                    older_asked: true,
                };
            }
            Join::Asked {
                at,
                older_asked: true,
                ..
            } if now.duration_since(at) >= GIVE_UP_AFTER => {
                c.join = Join::NoVoice;
            }
            _ => {}
        }

        if let Some(shared) = c.shared.clone() {
            let changed = {
                let new = control(&*host, &c, ptt, whisper);
                let mut ctl = shared.control();
                let changed =
                    ctl.input_device != new.input_device || ctl.output_device != new.output_device;
                *ctl = new;
                changed
            };
            if changed {
                shared.devices_changed.store(true, Ordering::Relaxed);
            }
            let range = c.secret.as_ref().map_or(48.0, |s| s.distance);
            place_voices(&*host, &shared, range);
            sync_state(host, &mut c);
        }
        if let Some((shared, _)) = c.test_audio.as_ref() {
            *shared.control() = control(&*host, &c, false, false);
        }
    }

    fn client_packet(&self, host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
        let Some(payload) = event.packet.custom_payload.as_ref() else {
            return;
        };
        let Some(name) = payload.channel.strip_prefix("voicechat:") else {
            return;
        };
        let mut c = client();
        let version = match (c.join, c.secret.as_ref()) {
            (_, Some(s)) => s.version,
            (Join::Asked { version, .. }, None) => version,
            _ => Version::V21,
        };
        match name {
            "secret" => match proto::parse_secret_any(&payload.data, version) {
                Ok(secret) => {
                    stop(&mut c);
                    joined(host, &mut c, secret);
                }
                Err(e) => log::warn!("Navi's Voice Chat: unreadable secret: {e:?}"),
            },
            "states" => {
                if let Ok(states) = proto::parse_states(version, &payload.data) {
                    c.states = states.into_iter().map(|s| (s.uuid, s)).collect();
                }
            }
            "state" => {
                if let Ok(s) = proto::parse_state(version, &payload.data) {
                    c.states.insert(s.uuid, s);
                }
            }
            "remove_state" => {
                if let Ok(uuid) = proto::parse_remove_state(&payload.data) {
                    c.states.remove(&uuid);
                }
            }
            _ => {}
        }
    }

    /// The voice indicator, bottom left, and who is talking, top left.
    fn render_gui_post(&self, host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>) {
        if !host.setting_bool(S_HUD).unwrap_or(true) {
            return;
        }
        let c = client();
        let Some(shared) = c.shared.as_ref() else {
            return;
        };
        let [_, h] = event.draw.size();
        let draw = &mut *event.draw;
        let (label, colour) = if !shared.connected.load(Ordering::Relaxed) {
            (tr(host, "hud.connecting", "Voice: connecting"), 0xFFAA_AAAA)
        } else if c.deafened {
            (tr(host, "hud.deafened", "Voice: deafened"), 0xFFFF_5555)
        } else if c.muted {
            (tr(host, "hud.muted", "Voice: muted"), 0xFFFF_5555)
        } else if shared.sending.load(Ordering::Relaxed) {
            (tr(host, "hud.talking", "Voice: talking"), 0xFF55_FF55)
        } else {
            (tr(host, "hud.on", "Voice: on"), 0xFFFF_FFFF)
        };
        draw_mic(draw, [4.0, h - 16.0], colour);
        draw.text(&label, [16.0, h - 14.0], colour, true);
        // Who is talking now.
        let talking: Vec<String> = shared
            .speakers()
            .values()
            .filter(|s| s.last_heard.elapsed() < Duration::from_millis(300))
            .map(|s| {
                c.states
                    .get(&s.sender)
                    .map_or_else(|| tr(host, "hud.someone", "Someone"), |p| p.name.clone())
            })
            .collect();
        for (i, name) in talking.iter().take(8).enumerate() {
            let y = 4.0 + i as f32 * 11.0;
            draw_mic(draw, [4.0, y], 0xFF55_FF55);
            draw.text(name, [16.0, y + 2.0], 0xFFFF_FFFF, true);
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if !is_panel(host) {
            return;
        }
        let mut c = client();
        // Without a voice connection, run the devices for a microphone test.
        if c.shared.is_none() && c.test_audio.is_none() {
            let shared = Shared::new(control(host, &c, false, false));
            let (tx, rx) = mpsc::channel();
            drop(rx);
            let audio = Audio::start(shared.clone(), tx);
            c.test_audio = Some((shared, audio));
        }
        let shared = c
            .shared
            .clone()
            .or_else(|| c.test_audio.as_ref().map(|(s, _)| s.clone()));
        let status = match (&c.join, shared.as_ref()) {
            (_, Some(s)) if s.audio_error.lock().ok().and_then(|e| e.clone()).is_some() => {
                let e = s
                    .audio_error
                    .lock()
                    .ok()
                    .and_then(|e| e.clone())
                    .unwrap_or_default();
                (
                    format!(
                        "{}: {e}",
                        tr(host, "status.audio_error", "Sound device error")
                    ),
                    false,
                )
            }
            (Join::Joined, Some(s)) if s.connected.load(Ordering::Relaxed) => (
                tr(host, "status.connected", "Connected to voice chat"),
                true,
            ),
            (Join::Joined, _) => (
                tr(host, "status.connecting", "Connecting to voice chat..."),
                false,
            ),
            (Join::Asked { .. }, _) => (
                tr(host, "status.asking", "Asking the server for voice chat..."),
                false,
            ),
            (Join::NoVoice, _) => (
                tr(host, "status.no_voice", "This server has no voice chat"),
                false,
            ),
            (Join::Idle, _) => (
                tr(host, "status.test", "Not on a server: microphone test"),
                true,
            ),
        };
        let default_name = tr(host, "panel.default_device", "System default");
        let view = panel::View {
            push_to_talk: host.setting_choice(S_ACTIVATION).unwrap_or(0) == 0,
            input: c
                .input_device
                .clone()
                .unwrap_or_else(|| default_name.clone()),
            output: c.output_device.clone().unwrap_or(default_name),
            mic_level: shared.as_ref().map_or(-100.0, |s| s.mic_level()),
            // On a server: whether the voice is going out. In the microphone test: whether it
            // would, so the threshold can be set without a server.
            sending: match (c.shared.as_ref(), shared.as_ref()) {
                (Some(s), _) => s.sending.load(Ordering::Relaxed),
                (None, Some(s)) => {
                    host.setting_choice(S_ACTIVATION).unwrap_or(0) != 0
                        && s.mic_level() >= panel::value(host, panel::THRESHOLD) as f32
                }
                (None, None) => false,
            },
            status: status.0,
            status_good: status.1,
        };
        drop(c);
        panel::draw(host, &mut *event.draw, event.screen.mouse, &view);
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if !is_panel(host) {
            return Flow::Continue;
        }
        let (action, taken) =
            panel::mouse_pressed(host, event.screen.mouse, event.button, event.modifiers);
        if let Some(action) = action {
            act(host, action);
        }
        if taken { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_mouse_dragged_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseDraggedPreEvent<'_>,
    ) -> Flow {
        let taken = is_panel(host) && panel::mouse_dragged(host, event.screen.mouse, event.button);
        if taken { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        if !is_panel(host) {
            return Flow::Continue;
        }
        let (save, taken) = panel::mouse_released(event.button);
        if let Some((key, v)) = save
            && let Some(s) = panel::slider(key)
        {
            host.set_setting(MOD_ID, key, &panel::format(v, s.step));
        }
        if taken { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_mouse_scrolled_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseScrolledPreEvent<'_>,
    ) -> Flow {
        if !is_panel(host) || event.scroll[1] == 0.0 {
            return Flow::Continue;
        }
        match panel::mouse_scrolled(host, event.screen.mouse, event.scroll[1]) {
            Some((key, v)) => {
                if let Some(s) = panel::slider(key) {
                    host.set_setting(MOD_ID, key, &panel::format(v, s.step));
                }
                Flow::Cancel
            }
            None => Flow::Continue,
        }
    }

    /// The panel key closes the panel again.
    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        let bound = host.mod_key(MOD_ID, KEY_PANEL).map(|(key, _)| key);
        if is_panel(host) && bound.as_deref() == Some(event.key) {
            panel::panel().close_requested = true;
            return Flow::Cancel;
        }
        Flow::Continue
    }
}

/// A panel button.
fn act(host: &dyn ClientHost, action: panel::Action) {
    match action {
        panel::Action::ToggleActivation => {
            let now = host.setting_choice(S_ACTIVATION).unwrap_or(0);
            host.set_setting(MOD_ID, S_ACTIVATION, if now == 0 { "1" } else { "0" });
        }
        panel::Action::NextInput | panel::Action::NextOutput => {
            let (inputs, outputs) = audio::device_names();
            let mut c = client();
            let input = action == panel::Action::NextInput;
            let list = if input { inputs } else { outputs };
            let current = if input {
                &c.input_device
            } else {
                &c.output_device
            };
            // System default, then each device in turn.
            let next = match current
                .as_ref()
                .and_then(|name| list.iter().position(|n| n == name))
            {
                None => list.first().cloned(),
                Some(i) => list.get(i + 1).cloned(),
            };
            if input {
                c.input_device = next;
            } else {
                c.output_device = next;
            }
            save_devices(host, &c);
            if let Some((shared, _)) = c.test_audio.as_ref() {
                *shared.control() = control(host, &c, false, false);
                shared.devices_changed.store(true, Ordering::Relaxed);
            }
        }
        panel::Action::Done => panel::panel().close_requested = true,
    }
    panel::invalidate();
}

/// A small microphone icon, 10 by 10 pixels, drawn with fills: original pixel art.
fn draw_mic(draw: &mut dyn mod_api::DrawContext, [x, y]: [f32; 2], colour: u32) {
    let shadow = 0xFF3F_3F3F;
    for (dx, dy, w, h) in [
        (3.0, 0.0, 4.0, 1.0),
        (2.0, 1.0, 6.0, 4.0),
        (3.0, 5.0, 4.0, 1.0),
        (1.0, 3.0, 1.0, 3.0),
        (8.0, 3.0, 1.0, 3.0),
        (2.0, 6.0, 6.0, 1.0),
        (4.0, 7.0, 2.0, 2.0),
        (2.0, 9.0, 6.0, 1.0),
    ] {
        draw.fill([x + dx + 1.0, y + dy + 1.0, w, h], shadow);
        draw.fill([x + dx, y + dy, w, h], colour);
    }
}
