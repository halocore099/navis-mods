//! Navi's Voice Chat: proximity voice chat for Horizon that works with Simple Voice Chat
//! servers (protocol versions 20 and 21: Simple Voice Chat 2.6 and 2.7).
//!
//! * Joins the server's voice chat over the game connection, then talks to its voice server
//!   over encrypted UDP, as that protocol describes. No code of Simple Voice Chat is used.
//! * Push to talk (Z) or voice activation, mute (M), deafen (N), a panel (J) with the voice
//!   settings, every player's volume and mute, and voice groups.
//! * Noise suppression on the microphone (RNNoise's network, through `nnnoiseless`).
//! * Nearby players' voices come from where they stand: left/right and fading with distance.
//! * Who is talking shows with their face, drawn by the game from their skin.
//! * Sound devices are opened by the mod itself, with the audio crate and version the game
//!   uses; nothing of the game is patched, so it keeps working across Horizon builds.

mod audio;
mod buf;
mod engine;
mod heads;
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
    ScreenCharTypedPreEvent, ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent,
    ScreenMouseButtonReleasedPreEvent, ScreenMouseDraggedPreEvent, ScreenMouseScrolledPreEvent,
    ScreenRenderPostEvent, ServerboundPlayPacket, SettingSpec,
};

use crate::audio::Audio;
use crate::buf::Uuid;
use crate::engine::{Control, Session, Shared};
use crate::proto::{Group, PlayerState, Secret, Version};
use crate::udp::SoundKind;

const MOD_ID: &str = "navis_voice_chat";

const KEY_PTT: &str = "push_to_talk";
const KEY_WHISPER: &str = "whisper";
const KEY_MUTE: &str = "mute";
const KEY_DEAFEN: &str = "deafen";
const KEY_PANEL: &str = "panel";

const S_ACTIVATION: &str = "activation";
const S_HUD: &str = "hud";
const S_DENOISE: &str = "denoise";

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
    /// Voice groups the server announced, and the one this player is in.
    groups: BTreeMap<Uuid, Group>,
    my_group: Option<Uuid>,
    /// A note about the last group request, for the panel (a wrong password).
    group_note: Option<String>,
    /// Plugin-channel messages waiting for the next tick (the screen hooks can't send).
    outbox: Vec<(&'static str, Vec<u8>)>,
    /// The volume chosen for each player (0 to 2), and whether they are muted.
    volumes: BTreeMap<Uuid, (f64, bool)>,
    volumes_loaded: bool,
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
    groups: BTreeMap::new(),
    my_group: None,
    group_note: None,
    outbox: Vec::new(),
    volumes: BTreeMap::new(),
    volumes_loaded: false,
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
        denoise: host.setting_bool(S_DENOISE).unwrap_or(true),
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

const VOLUMES_FILE: &str = "volumes.txt";

/// The volume of each player, one per line: their UUID, the volume, and 1 when muted.
fn load_volumes(host: &dyn ClientHost, c: &mut Client) {
    if c.volumes_loaded {
        return;
    }
    c.volumes_loaded = true;
    let Ok(path) = ConfigPath::new(VOLUMES_FILE) else {
        return;
    };
    let Ok(bytes) = host.data_files().read(&path) else {
        return;
    };
    for line in String::from_utf8_lossy(&bytes).lines() {
        let mut parts = line.split_whitespace();
        let (Some(uuid), Some(volume), muted) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(uuid), Ok(volume)) = (u128::from_str_radix(uuid, 16), volume.parse::<f64>()) else {
            continue;
        };
        let volume = volume.clamp(panel::PLAYER_VOLUME.min, panel::PLAYER_VOLUME.max);
        c.volumes.insert(uuid, (volume, muted == Some("1")));
    }
}

fn save_volumes(host: &dyn ClientHost, c: &Client) {
    let mut text = String::new();
    for (uuid, (volume, muted)) in &c.volumes {
        // Players left at full volume and not muted need no line.
        if (*volume - 1.0).abs() > 1e-6 || *muted {
            text.push_str(&format!("{uuid:032x} {volume:.2} {}\n", u8::from(*muted)));
        }
    }
    if let Ok(path) = ConfigPath::new(VOLUMES_FILE) {
        let _ = host.data_files().write(&path, text.as_bytes());
    }
}

/// A player's volume as heard: 0 when muted, else the chosen volume (the panel's slider while
/// it is dragged).
fn player_gain(c: &Client, uuid: Uuid) -> f32 {
    if let Some(v) = panel::player_volume_dragged(uuid) {
        return v as f32;
    }
    match c.volumes.get(&uuid) {
        Some((_, true)) => 0.0,
        Some((v, false)) => *v as f32,
        None => 1.0,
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
    c.groups.clear();
    c.my_group = None;
    c.group_note = None;
    c.outbox.clear();
    c.join = Join::Idle;
    nearby().clear();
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
/// The players loaded near this one that the voice server knows (this one included): their
/// entity and where their feet are, by UUID. Refreshed each tick by `scan_nearby`.
static NEARBY: Mutex<BTreeMap<Uuid, (EntityRef, [f64; 3])>> = Mutex::new(BTreeMap::new());

fn nearby() -> MutexGuard<'static, BTreeMap<Uuid, (EntityRef, [f64; 3])>> {
    NEARBY.lock().unwrap_or_else(|p| p.into_inner())
}

/// A loaded player's entity, for drawing their face.
pub(crate) fn nearby_entity(uuid: Uuid) -> Option<EntityRef> {
    NEARBY.try_lock().ok()?.get(&uuid).map(|(e, _)| *e)
}

/// Where a loaded player stands, if they are loaded here.
fn nearby_position(uuid: Uuid) -> Option<[f64; 3]> {
    nearby().get(&uuid).map(|(_, at)| *at)
}

/// Find the players the server tracks to this client within `range` blocks, and match them to
/// the voice server's players. On a client, `host.player` finds only this player and an
/// entity's UUID is not readable, so the level's entities are walked and matched by the
/// profile name each player has on both sides.
fn scan_nearby(host: &dyn ClientHost, c: &Client, range: f64) {
    let as_host: &dyn Host = host;
    let mut found = BTreeMap::new();
    let by_name: BTreeMap<&str, Uuid> = c
        .states
        .values()
        .map(|s| (s.name.as_str(), s.uuid))
        .collect();
    if let Some(me) = host.local_player().map(EntityRef::from)
        && let (Some(at), Some(level)) = (me.position(as_host), me.level(as_host))
    {
        if let Some(own) = own_uuid(c) {
            found.insert(own, (me, at));
        }
        let r = range.max(16.0);
        let entities = level
            .entities_in(
                as_host,
                [at[0] - r, at[1] - r, at[2] - r],
                [at[0] + r, at[1] + r, at[2] + r],
            )
            .unwrap_or_default();
        for entity in entities {
            if entity == me {
                continue;
            }
            let Some(uuid) = entity
                .name(as_host)
                .and_then(|name| by_name.get(name.as_str()).copied())
            else {
                continue;
            };
            if let Some(pos) = entity.position(as_host) {
                found.insert(uuid, (entity, pos));
            }
        }
    }
    *nearby() = found;
}

fn place_voices(host: &dyn ClientHost, c: &Client, shared: &Shared, range: f64) {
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
                match nearby_position(speaker.sender) {
                    Some(at) => {
                        mix::spatial_gain(listener, yaw, [at[0], at[1] + EYE_HEIGHT, at[2]], range)
                    }
                    // Not loaded here (too far, or out of sight): heard from straight ahead.
                    None => (0.7, 0.7),
                }
            }
        };
        let gain = player_gain(c, speaker.sender);
        speaker.gain = (speaker.gain.0 * gain, speaker.gain.1 * gain);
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
            SettingSpec::toggle(S_DENOISE, format!("{MOD_ID}.setting.{S_DENOISE}"), true),
            S_DENOISE,
        ));
        let _ = r.register_setting(setting(
            SettingSpec::toggle(S_HUD, format!("{MOD_ID}.setting.{S_HUD}"), true),
            S_HUD,
        ));
        let _ = r.register_setting(setting(
            SettingSpec::toggle(
                heads::S_FACES,
                format!("{MOD_ID}.setting.{}", heads::S_FACES),
                true,
            ),
            heads::S_FACES,
        ));
        log::info!("Navi's Voice Chat loaded");
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        let mut c = client();
        load_devices(&*host, &mut c);
        load_volumes(&*host, &mut c);

        // The panel: finish a requested close, notice Escape, open it on its key.
        if panel::panel().close_requested {
            host.mod_screen_close(MOD_ID);
        }
        let panel_open = is_panel(&*host);
        if panel::panel().open
            && !panel_open
            && let Some((target, v)) = panel::closed()
        {
            // A slider still held when the panel closed (the client is locked here).
            match target {
                panel::Target::Setting(key) => host.set_setting(MOD_ID, key, &v.to_string()),
                panel::Target::Player(uuid) => {
                    let muted = c.volumes.get(&uuid).is_some_and(|(_, m)| *m);
                    c.volumes.insert(uuid, (v, muted));
                    save_volumes(&*host, &c);
                }
            }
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
            scan_nearby(&*host, &c, range);
            place_voices(&*host, &c, &shared, range);
            sync_state(host, &mut c);
            // What the panel's buttons asked for: at most a few a tick, well under the
            // server's limit of 16 a second.
            let outbox: Vec<_> = c.outbox.drain(..).take(4).collect();
            for (channel, data) in outbox {
                send_payload(host, channel, &data);
            }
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
            "add_group" => {
                if let Ok(group) = proto::parse_add_group(&payload.data) {
                    c.groups.insert(group.id, group);
                }
            }
            "remove_group" => {
                if let Ok(id) = proto::parse_remove_group(&payload.data) {
                    c.groups.remove(&id);
                }
            }
            "joined_group" => {
                if let Ok((group, wrong_password)) = proto::parse_joined_group(&payload.data) {
                    c.my_group = group;
                    c.group_note =
                        wrong_password.then(|| tr(host, "group.wrong_password", "Wrong password"));
                    if group.is_some() {
                        panel::joined();
                    }
                    panel::invalidate();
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
        let talking: Vec<(Uuid, String)> = shared
            .speakers()
            .values()
            .filter(|s| s.last_heard.elapsed() < Duration::from_millis(300))
            .map(|s| {
                let name = c
                    .states
                    .get(&s.sender)
                    .map_or_else(|| tr(host, "hud.someone", "Someone"), |p| p.name.clone());
                (s.sender, name)
            })
            .collect();
        for (i, (uuid, name)) in talking.iter().take(8).enumerate() {
            let y = 4.0 + i as f32 * 15.0;
            draw.fill(
                [1.0, y - 1.0, 18.0 + draw.text_width(name) + 3.0, 14.0],
                0x6000_0000,
            );
            heads::draw(host, draw, *uuid, name, [2.0, y]);
            draw.text(name, [17.0, y + 2.0], 0xFF55_FF55, true);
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
        let view = view(host, &c);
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
        if let Some((target, v)) = save {
            save_slider(host, target, v);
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
        let volumes = client().volumes.clone();
        let volume = |u: Uuid| volumes.get(&u).map_or(1.0, |(v, _)| *v);
        if let Some((target, v)) =
            panel::mouse_scrolled(host, volume, event.screen.mouse, event.scroll[1])
        {
            save_slider(host, target, v);
        }
        Flow::Cancel
    }

    /// Keys go to a text field being typed in; otherwise the panel key closes the panel.
    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if !is_panel(host) {
            return Flow::Continue;
        }
        let bound = host.mod_key(MOD_ID, KEY_PANEL).map(|(key, _)| key);
        if !panel::typing() && bound.as_deref() == Some(event.key) {
            panel::panel().close_requested = true;
            return Flow::Cancel;
        }
        let (action, taken) = panel::key_pressed(host, event.key, event.modifiers);
        if let Some(action) = action {
            act(host, action);
        }
        if taken { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_char_typed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenCharTypedPreEvent<'_>,
    ) -> Flow {
        if is_panel(host) && panel::char_typed(host, event.c) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

/// Save a slider let go of: a setting, or a player's volume.
fn save_slider(host: &dyn ClientHost, target: panel::Target, v: f64) {
    match target {
        panel::Target::Setting(key) => {
            if let Some(s) = panel::slider(key) {
                host.set_setting(MOD_ID, key, &panel::format(v, s.step));
            }
        }
        panel::Target::Player(uuid) => {
            let mut c = client();
            let v = panel::snap(v, panel::PLAYER_VOLUME.step);
            let muted = c.volumes.get(&uuid).is_some_and(|(_, m)| *m);
            c.volumes.insert(uuid, (v, muted));
            save_volumes(host, &c);
        }
    }
}

/// This player's own UUID on the voice server.
fn own_uuid(c: &Client) -> Option<Uuid> {
    c.secret.as_ref().map(|s| s.player)
}

/// The other players the server told about, by name.
fn others(c: &Client) -> Vec<&PlayerState> {
    let me = own_uuid(c);
    let mut players: Vec<&PlayerState> = c.states.values().filter(|s| Some(s.uuid) != me).collect();
    players.sort_by_key(|s| s.name.to_lowercase());
    players
}

/// Groups the panel lists: the server's, without hidden ones, by name.
fn visible_groups(c: &Client) -> Vec<&Group> {
    let mut groups: Vec<&Group> = c
        .groups
        .values()
        .filter(|g| !g.hidden || Some(g.id) == c.my_group)
        .collect();
    groups.sort_by_key(|g| g.name.to_lowercase());
    groups
}

fn group_row(c: &Client, g: &Group, talking: &[Uuid]) -> panel::GroupRow {
    let mut members: Vec<panel::Member> = c
        .states
        .values()
        .filter(|s| s.group == Some(g.id))
        .map(|s| panel::Member {
            uuid: s.uuid,
            name: s.name.clone(),
            talking: talking.contains(&s.uuid)
                || (Some(s.uuid) == own_uuid(c)
                    && c.shared
                        .as_ref()
                        .is_some_and(|sh| sh.sending.load(Ordering::Relaxed))),
        })
        .collect();
    members.sort_by_key(|m| m.name.to_lowercase());
    panel::GroupRow {
        id: g.id,
        name: g.name.clone(),
        has_password: g.has_password,
        kind: g.kind,
        members,
    }
}

/// Everything the panel shows.
fn view(host: &dyn ClientHost, c: &Client) -> panel::View {
    let shared = c
        .shared
        .clone()
        .or_else(|| c.test_audio.as_ref().map(|(s, _)| s.clone()));
    let audio_error = shared
        .as_ref()
        .and_then(|s| s.audio_error.lock().ok().and_then(|e| e.clone()));
    let (status, status_good) = match (&c.join, shared.as_ref()) {
        (_, Some(_)) if audio_error.is_some() => (
            format!(
                "{}: {}",
                tr(host, "status.audio_error", "Sound device error"),
                audio_error.unwrap_or_default()
            ),
            false,
        ),
        _ if c.group_note.is_some() => (c.group_note.clone().unwrap_or_default(), false),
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
    let talking: Vec<Uuid> = c.shared.as_ref().map_or_else(Vec::new, |s| {
        s.speakers()
            .values()
            .filter(|s| s.last_heard.elapsed() < Duration::from_millis(300))
            .map(|s| s.sender)
            .collect()
    });
    // How far each player is, where they are loaded.
    let as_host: &dyn Host = host;
    let me = host
        .local_player()
        .and_then(|p| EntityRef::from(p).position(as_host));
    let distance = |uuid: Uuid| -> Option<f64> {
        let me = me?;
        let at = nearby_position(uuid)?;
        Some(((at[0] - me[0]).powi(2) + (at[1] - me[1]).powi(2) + (at[2] - me[2]).powi(2)).sqrt())
    };
    let players = others(c)
        .into_iter()
        .map(|s| {
            let (volume, muted) = c.volumes.get(&s.uuid).copied().unwrap_or((1.0, false));
            panel::PlayerRow {
                uuid: s.uuid,
                name: s.name.clone(),
                volume,
                muted,
                has_voice: !s.disabled && !s.disconnected,
                talking: talking.contains(&s.uuid),
                distance: distance(s.uuid),
            }
        })
        .collect();
    let default_name = tr(host, "panel.default_device", "System default");
    let push_to_talk = host.setting_choice(S_ACTIVATION).unwrap_or(0) == 0;
    panel::View {
        push_to_talk,
        denoise: host.setting_bool(S_DENOISE).unwrap_or(true),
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
                !push_to_talk && s.mic_level() >= panel::value(host, panel::THRESHOLD) as f32
            }
            (None, None) => false,
        },
        status,
        status_good,
        on_voice: c.join == Join::Joined,
        range: c.secret.as_ref().map_or(48.0, |s| s.distance),
        players,
        groups_enabled: c.secret.as_ref().is_some_and(|s| s.groups),
        groups: visible_groups(c)
            .into_iter()
            .map(|g| group_row(c, g, &talking))
            .collect(),
        my_group: c
            .my_group
            .and_then(|id| c.groups.get(&id))
            .map(|g| group_row(c, g, &talking)),
    }
}

/// A panel button.
fn act(host: &dyn ClientHost, action: panel::Action) {
    match action {
        panel::Action::Tab(tab) => panel::show(tab),
        panel::Action::ToggleActivation => {
            let now = host.setting_choice(S_ACTIVATION).unwrap_or(0);
            host.set_setting(MOD_ID, S_ACTIVATION, if now == 0 { "1" } else { "0" });
        }
        panel::Action::ToggleDenoise => {
            let on = host.setting_bool(S_DENOISE).unwrap_or(true);
            host.set_setting(MOD_ID, S_DENOISE, if on { "false" } else { "true" });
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
        panel::Action::MutePlayer(uuid) => {
            let mut c = client();
            let (volume, muted) = c.volumes.get(&uuid).copied().unwrap_or((1.0, false));
            c.volumes.insert(uuid, (volume, !muted));
            save_volumes(host, &c);
        }
        panel::Action::TogglePlayersShown => panel::toggle_everyone(),
        panel::Action::JoinGroup(id) => {
            let mut c = client();
            if c.groups.get(&id).is_some_and(|g| g.has_password) {
                drop(c);
                panel::group_page(panel::GroupPage::Join(id));
            } else {
                c.group_note = None;
                c.outbox
                    .push(("voicechat:set_group", proto::set_group(id, "")));
            }
        }
        panel::Action::JoinWithPassword(id) => {
            let password = panel::field(panel::Field::JoinPassword);
            if password.is_empty() {
                return;
            }
            let mut c = client();
            c.group_note = None;
            c.outbox
                .push(("voicechat:set_group", proto::set_group(id, &password)));
        }
        panel::Action::LeaveGroup => {
            let mut c = client();
            c.group_note = None;
            c.outbox.push(("voicechat:leave_group", Vec::new()));
        }
        panel::Action::OpenCreate => panel::group_page(panel::GroupPage::Create),
        panel::Action::Back => {
            client().group_note = None;
            panel::group_page(panel::GroupPage::List);
        }
        panel::Action::SetKind(kind) => panel::set_kind(kind),
        panel::Action::CreateGroup => {
            let name = panel::field(panel::Field::Name).trim().to_string();
            let password = panel::field(panel::Field::Password);
            let kind = panel::panel().kind;
            let mut c = client();
            if name.is_empty() || c.my_group.is_some() || c.join != Join::Joined {
                return;
            }
            c.group_note = None;
            c.outbox.push((
                "voicechat:create_group",
                proto::create_group(&name, &password, kind),
            ));
        }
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
