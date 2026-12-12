//! The voice protocol's messages over the game connection (plugin channels), for servers that
//! run Simple Voice Chat. Written from the protocol's description; no code of that mod is used.
//!
//! Two protocol versions are live: 2.6 servers speak 20 and 2.7 servers 21. They differ only in
//! a few fields, noted where they do.

use crate::buf::{BufError, McReader, McWriter, Uuid};

/// A protocol version this client speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    /// Simple Voice Chat 2.6 servers.
    V20,
    /// Simple Voice Chat 2.7 servers.
    V21,
}

impl Version {
    pub fn number(self) -> i32 {
        match self {
            Version::V20 => 20,
            Version::V21 => 21,
        }
    }
}

/// The channels this client reads and writes, announced with `minecraft:register`.
pub const CHANNELS: [&str; 13] = [
    "voicechat:request_secret",
    "voicechat:secret",
    "voicechat:update_state",
    "voicechat:client_state",
    "voicechat:state",
    "voicechat:states",
    "voicechat:remove_state",
    "voicechat:add_group",
    "voicechat:remove_group",
    "voicechat:joined_group",
    "voicechat:leave_group",
    "voicechat:set_group",
    "voicechat:create_group",
];

/// The `minecraft:register` payload: channel ids separated by NUL bytes.
pub fn register_payload() -> Vec<u8> {
    CHANNELS.join("\0").into_bytes()
}

/// The body of a `minecraft:custom_payload` packet: the channel id, then the payload bytes.
pub fn custom_payload_body(channel: &str, data: &[u8]) -> Vec<u8> {
    let mut w = McWriter::new();
    w.utf(channel).raw(data);
    w.finish()
}

/// `voicechat:request_secret`: ask the server for this player's secret.
pub fn request_secret(version: Version) -> Vec<u8> {
    McWriter::new().i32(version.number()).finish()
}

/// The Opus application the server asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Voip,
    Audio,
    LowDelay,
}

/// `voicechat:secret`: what the client needs to open the voice connection.
#[derive(Clone, Debug, PartialEq)]
pub struct Secret {
    pub version: Version,
    /// The AES-128 key for every voice packet.
    pub key: [u8; 16],
    /// The id voice packets are sent under (v21); the player's own UUID on v20.
    pub connection_id: Uuid,
    pub port: u16,
    pub player: Uuid,
    pub codec: Codec,
    pub mtu: usize,
    pub distance: f64,
    pub keep_alive_ms: u32,
    pub groups: bool,
    pub voice_host: String,
    pub allow_recording: bool,
}

/// Read a secret sent for `version`. The whole payload must be used, so reading with the wrong
/// version fails rather than giving nonsense.
pub fn parse_secret(version: Version, data: &[u8]) -> Result<Secret, BufError> {
    let mut r = McReader::new(data);
    let mut key = [0; 16];
    key.copy_from_slice(r.take(16)?);
    let connection = match version {
        Version::V21 => Some(r.uuid()?),
        Version::V20 => None,
    };
    let port = r.i32()?;
    let player = r.uuid()?;
    let codec = match r.u8()? {
        1 => Codec::Audio,
        2 => Codec::LowDelay,
        _ => Codec::Voip,
    };
    let mtu = r.i32()?.clamp(512, 2048) as usize;
    let distance = r.f64()?;
    let keep_alive = r.i32()?.max(100) as u32;
    let groups = r.bool()?;
    let voice_host = r.utf(32767)?;
    let allow_recording = r.bool()?;
    if r.remaining() != 0 {
        return Err(BufError::Length);
    }
    let port = u16::try_from(port).map_err(|_| BufError::Length)?;
    Ok(Secret {
        version,
        key,
        connection_id: connection.unwrap_or(player),
        port,
        player,
        codec,
        mtu,
        distance,
        keep_alive_ms: keep_alive,
        groups,
        voice_host,
        allow_recording,
    })
}

/// Read a secret when either version may have answered: 21's carries one UUID more.
pub fn parse_secret_any(data: &[u8], prefer: Version) -> Result<Secret, BufError> {
    let other = match prefer {
        Version::V20 => Version::V21,
        Version::V21 => Version::V20,
    };
    parse_secret(prefer, data).or_else(|_| parse_secret(other, data))
}

/// The client's own state: `client_state` (v21) or `update_state` (v20), with its channel.
pub fn own_state(version: Version, muted: bool, disabled: bool) -> (&'static str, Vec<u8>) {
    match version {
        Version::V21 => (
            "voicechat:client_state",
            McWriter::new().bool(muted).bool(disabled).finish(),
        ),
        Version::V20 => (
            "voicechat:update_state",
            McWriter::new().bool(disabled).finish(),
        ),
    }
}

/// What the server says about one player.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    pub uuid: Uuid,
    pub name: String,
    pub muted: bool,
    pub disabled: bool,
    pub disconnected: bool,
    pub group: Option<Uuid>,
}

fn read_state(version: Version, r: &mut McReader<'_>) -> Result<PlayerState, BufError> {
    match version {
        Version::V21 => {
            let flags = r.u8()?;
            let uuid = r.uuid()?;
            let name = r.utf(256)?;
            let group = if flags & 0x20 != 0 {
                Some(r.uuid()?)
            } else {
                None
            };
            Ok(PlayerState {
                uuid,
                name,
                muted: flags & 0x03 != 0,
                disabled: flags & 0x0C != 0,
                disconnected: flags & 0x10 != 0,
                group,
            })
        }
        Version::V20 => {
            let disabled = r.bool()?;
            let disconnected = r.bool()?;
            let uuid = r.uuid()?;
            let name = r.utf(32767)?;
            let group = if r.bool()? { Some(r.uuid()?) } else { None };
            Ok(PlayerState {
                uuid,
                name,
                muted: false,
                disabled,
                disconnected,
                group,
            })
        }
    }
}

/// `voicechat:state`: one player.
pub fn parse_state(version: Version, data: &[u8]) -> Result<PlayerState, BufError> {
    read_state(version, &mut McReader::new(data))
}

/// `voicechat:states`: every player.
pub fn parse_states(version: Version, data: &[u8]) -> Result<Vec<PlayerState>, BufError> {
    let mut r = McReader::new(data);
    let n = r.i32()?;
    let n = usize::try_from(n).map_err(|_| BufError::Length)?;
    let mut out = Vec::with_capacity(n.min(1024));
    for _ in 0..n {
        out.push(read_state(version, &mut r)?);
    }
    Ok(out)
}

/// `voicechat:remove_state`: the player who left.
pub fn parse_remove_state(data: &[u8]) -> Result<Uuid, BufError> {
    McReader::new(data).uuid()
}

/// How a group's members hear the players around them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupKind {
    /// Members hear each other anywhere, and nearby players too.
    Normal,
    /// As normal, and nearby players outside the group hear the members.
    Open,
    /// Members hear only each other.
    Isolated,
}

impl GroupKind {
    pub const ALL: [GroupKind; 3] = [GroupKind::Normal, GroupKind::Open, GroupKind::Isolated];

    fn from_wire(v: i16) -> Self {
        match v {
            1 => GroupKind::Open,
            2 => GroupKind::Isolated,
            _ => GroupKind::Normal,
        }
    }

    fn to_wire(self) -> i16 {
        match self {
            GroupKind::Normal => 0,
            GroupKind::Open => 1,
            GroupKind::Isolated => 2,
        }
    }
}

/// The longest group name the server takes.
pub const GROUP_NAME_MAX: usize = 24;
/// The longest group password the server takes.
pub const GROUP_PASSWORD_MAX: usize = 32;

/// A voice group the server announced (`voicechat:add_group`).
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub has_password: bool,
    pub persistent: bool,
    pub hidden: bool,
    pub kind: GroupKind,
}

fn i16_be(r: &mut McReader<'_>) -> Result<i16, BufError> {
    let b = r.take(2)?;
    Ok(i16::from_be_bytes([b[0], b[1]]))
}

/// `voicechat:add_group`. Older servers leave out the hidden flag; both layouts are read.
pub fn parse_add_group(data: &[u8]) -> Result<Group, BufError> {
    let mut r = McReader::new(data);
    let id = r.uuid()?;
    let name = r.utf(512)?;
    let has_password = r.bool()?;
    let persistent = r.bool()?;
    let hidden = match r.remaining() {
        3 => r.bool()?,
        2 => false,
        _ => return Err(BufError::Length),
    };
    let kind = GroupKind::from_wire(i16_be(&mut r)?);
    Ok(Group {
        id,
        name,
        has_password,
        persistent,
        hidden,
        kind,
    })
}

/// `voicechat:remove_group`: the group that is gone.
pub fn parse_remove_group(data: &[u8]) -> Result<Uuid, BufError> {
    McReader::new(data).uuid()
}

/// `voicechat:joined_group`: the group this player is in now, and whether a join failed on
/// its password.
pub fn parse_joined_group(data: &[u8]) -> Result<(Option<Uuid>, bool), BufError> {
    let mut r = McReader::new(data);
    let group = if r.bool()? { Some(r.uuid()?) } else { None };
    let wrong_password = r.remaining() > 0 && r.bool()?;
    Ok((group, wrong_password))
}

fn optional_password(w: &mut McWriter, password: &str) {
    if password.is_empty() {
        w.bool(false);
    } else {
        w.bool(true).utf(password);
    }
}

/// `voicechat:set_group`: join group `id`, with its password if it has one.
pub fn set_group(id: Uuid, password: &str) -> Vec<u8> {
    let mut w = McWriter::new();
    w.uuid(id);
    optional_password(&mut w, password);
    w.finish()
}

/// `voicechat:create_group`: make a group and join it.
pub fn create_group(name: &str, password: &str, kind: GroupKind) -> Vec<u8> {
    let mut w = McWriter::new();
    w.utf(name);
    optional_password(&mut w, password);
    w.raw(&kind.to_wire().to_be_bytes());
    w.finish()
}

/// Where to send voice: the secret's voice host if it names one, else the game server's host,
/// with the secret's port unless the voice host gives its own.
pub fn voice_address(voice_host: &str, game_host: &str, port: u16) -> (String, u16) {
    let host = voice_host.trim();
    if host.is_empty() || host.starts_with("rtc-") {
        return (game_host.to_string(), port);
    }
    if let Ok(p) = host.parse::<u16>() {
        return (game_host.to_string(), p);
    }
    // `[v6]:port`, `host:port`, or a bare host.
    if let Some(rest) = host.strip_prefix('[')
        && let Some((addr, tail)) = rest.split_once(']')
    {
        let p = tail
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(port);
        return (addr.to_string(), p);
    }
    match host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h.to_string(), p.parse().unwrap_or(port)),
        _ => (host.to_string(), port),
    }
}

/// The host part of the address the game joined (`play.example.com:25565` → `play.example.com`).
pub fn game_host(address: &str) -> String {
    let a = address.trim();
    if let Some(rest) = a.strip_prefix('[')
        && let Some((addr, _)) = rest.split_once(']')
    {
        return addr.to_string();
    }
    match a.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && p.parse::<u16>().is_ok() => h.to_string(),
        _ => a.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret_bytes(version: Version) -> Vec<u8> {
        let mut w = McWriter::new();
        w.raw(&[7; 16]);
        if version == Version::V21 {
            w.uuid(0xAA);
        }
        w.i32(24454)
            .uuid(0xBB)
            .u8(0)
            .i32(1275)
            .raw(&48.0f64.to_be_bytes())
            .i32(1000)
            .bool(true)
            .utf("")
            .bool(false);
        w.finish()
    }

    #[test]
    fn secrets_read_for_their_version_only() {
        let v21 = parse_secret(Version::V21, &secret_bytes(Version::V21)).unwrap();
        assert_eq!(v21.connection_id, 0xAA);
        assert_eq!(v21.player, 0xBB);
        assert_eq!(v21.port, 24454);
        assert_eq!(v21.key, [7; 16]);
        assert_eq!(v21.distance, 48.0);
        assert_eq!(v21.keep_alive_ms, 1000);
        assert!(v21.groups);
        let v20 = parse_secret(Version::V20, &secret_bytes(Version::V20)).unwrap();
        // On 2.6 voice packets go under the player's UUID.
        assert_eq!(v20.connection_id, 0xBB);
        assert!(parse_secret(Version::V20, &secret_bytes(Version::V21)).is_err());
        assert!(parse_secret(Version::V21, &secret_bytes(Version::V20)).is_err());
        assert_eq!(
            parse_secret_any(&secret_bytes(Version::V20), Version::V21)
                .unwrap()
                .version,
            Version::V20
        );
    }

    #[test]
    fn states_read_in_both_layouts() {
        let mut w = McWriter::new();
        w.i32(2)
            .u8(0x01 | 0x20)
            .uuid(1)
            .utf("Alex")
            .uuid(9)
            .u8(0x10)
            .uuid(2)
            .utf("Steve");
        let states = parse_states(Version::V21, &w.finish()).unwrap();
        assert_eq!(states.len(), 2);
        assert!(states[0].muted && states[0].group == Some(9));
        assert!(states[1].disconnected && states[1].group.is_none());

        let mut w = McWriter::new();
        w.bool(true).bool(false).uuid(3).utf("Navi").bool(false);
        let s = parse_state(Version::V20, &w.finish()).unwrap();
        assert!(s.disabled && !s.disconnected);
        assert_eq!(s.name, "Navi");
    }

    #[test]
    fn requests_and_own_state_are_laid_out_as_the_server_reads_them() {
        assert_eq!(request_secret(Version::V21), vec![0, 0, 0, 21]);
        assert_eq!(
            own_state(Version::V21, true, false),
            ("voicechat:client_state", vec![1, 0])
        );
        assert_eq!(
            own_state(Version::V20, true, true),
            ("voicechat:update_state", vec![1])
        );
        let body = custom_payload_body("voicechat:request_secret", &[0, 0, 0, 20]);
        assert_eq!(body[0] as usize, "voicechat:request_secret".len());
        assert!(register_payload().split(|b| *b == 0).count() == CHANNELS.len());
    }

    #[test]
    fn groups_read_and_write_as_the_server_does() {
        let mut w = McWriter::new();
        w.uuid(5)
            .utf("Crew")
            .bool(true)
            .bool(false)
            .bool(true)
            .raw(&2i16.to_be_bytes());
        let g = parse_add_group(&w.finish()).unwrap();
        assert_eq!(g.id, 5);
        assert_eq!(g.name, "Crew");
        assert!(g.has_password && !g.persistent && g.hidden);
        assert_eq!(g.kind, GroupKind::Isolated);
        // Without the hidden flag.
        let mut w = McWriter::new();
        w.uuid(6)
            .utf("Old")
            .bool(false)
            .bool(true)
            .raw(&1i16.to_be_bytes());
        let g = parse_add_group(&w.finish()).unwrap();
        assert!(!g.hidden && g.persistent);
        assert_eq!(g.kind, GroupKind::Open);

        let mut w = McWriter::new();
        w.bool(true).uuid(5).bool(false);
        assert_eq!(parse_joined_group(&w.finish()).unwrap(), (Some(5), false));
        assert_eq!(parse_joined_group(&[0, 1]).unwrap(), (None, true));

        let mut expected = McWriter::new();
        expected.uuid(5).bool(true).utf("pw");
        assert_eq!(set_group(5, "pw"), expected.finish());
        let mut expected = McWriter::new();
        expected.utf("Crew").bool(false).raw(&[0, 1]);
        assert_eq!(create_group("Crew", "", GroupKind::Open), expected.finish());
    }

    #[test]
    fn the_voice_address_follows_the_secret() {
        assert_eq!(
            voice_address("", "mc.example.com", 24454),
            ("mc.example.com".into(), 24454)
        );
        assert_eq!(
            voice_address("24500", "mc.example.com", 24454),
            ("mc.example.com".into(), 24500)
        );
        assert_eq!(
            voice_address("voice.example.com:1234", "x", 24454),
            ("voice.example.com".into(), 1234)
        );
        assert_eq!(
            voice_address("voice.example.com", "x", 24454),
            ("voice.example.com".into(), 24454)
        );
        assert_eq!(voice_address("[::1]:99", "x", 24454), ("::1".into(), 99));
        assert_eq!(voice_address("rtc-local", "x", 5), ("x".into(), 5));
        assert_eq!(game_host("play.example.com:25565"), "play.example.com");
        assert_eq!(game_host("play.example.com"), "play.example.com");
        assert_eq!(game_host("[2001:db8::1]:25565"), "2001:db8::1");
    }
}
