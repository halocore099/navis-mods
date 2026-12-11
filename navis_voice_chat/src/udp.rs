//! The voice connection's UDP packets: framing, AES-128-GCM, and the packet bodies.
//! Written from the protocol's description.
//!
//! Every datagram starts with `0xFF`. Client to server: the connection id (v21) or player UUID
//! (v20), then a VarInt-length encrypted payload. Server to client: just the encrypted payload.
//! The encrypted payload is a random 12-byte IV, the ciphertext and the 16-byte tag; inside is
//! a packet id byte and the packet's body.

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes128Gcm, Nonce};

use crate::buf::{BufError, McReader, McWriter, Uuid};
use crate::proto::Version;

const MAGIC: u8 = 0xFF;
const IV: usize = 12;
/// The largest datagram either side sends.
pub const MAX_DATAGRAM: usize = 2048;
/// The largest Opus frame a packet may carry.
pub const MAX_OPUS: usize = 1275;

const MIC: u8 = 0x01;
const PLAYER_SOUND: u8 = 0x02;
const GROUP_SOUND: u8 = 0x03;
const LOCATION_SOUND: u8 = 0x04;
const AUTHENTICATE: u8 = 0x05;
const AUTHENTICATE_ACK: u8 = 0x06;
const PING: u8 = 0x07;
const KEEP_ALIVE: u8 = 0x08;
const CONNECTION_CHECK: u8 = 0x09;
const CONNECTION_CHECK_ACK: u8 = 0x0A;

/// Why a datagram was dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PacketError {
    Wire(BufError),
    /// Not a voice datagram.
    Magic,
    /// The tag did not check out: another key, or damaged.
    Decrypt,
    /// A packet id this client doesn't know.
    Unknown(u8),
}

impl From<BufError> for PacketError {
    fn from(e: BufError) -> Self {
        PacketError::Wire(e)
    }
}

/// The cipher for one connection's secret.
pub struct Crypto {
    cipher: Aes128Gcm,
}

impl Crypto {
    pub fn new(key: &[u8; 16]) -> Self {
        Self {
            cipher: Aes128Gcm::new(key.into()),
        }
    }

    /// `plain` sealed under a fresh random IV: `IV || ciphertext || tag`.
    pub fn seal(&self, plain: &[u8]) -> Vec<u8> {
        let iv = Aes128Gcm::generate_nonce(&mut OsRng);
        let sealed = self
            .cipher
            .encrypt(&iv, plain)
            .expect("AES-GCM sealing a small buffer cannot fail");
        let mut out = Vec::with_capacity(IV + sealed.len());
        out.extend_from_slice(&iv);
        out.extend_from_slice(&sealed);
        out
    }

    /// The plaintext of `IV || ciphertext || tag`, if its tag checks out.
    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, PacketError> {
        if sealed.len() < IV + 16 {
            return Err(PacketError::Decrypt);
        }
        let (iv, rest) = sealed.split_at(IV);
        self.cipher
            .decrypt(Nonce::from_slice(iv), rest)
            .map_err(|_| PacketError::Decrypt)
    }
}

/// A datagram to the server: `0xFF`, the sender id, the sealed packet.
pub fn frame_to_server(crypto: &Crypto, sender: Uuid, id: u8, body: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(1 + body.len());
    plain.push(id);
    plain.extend_from_slice(body);
    let sealed = crypto.seal(&plain);
    let mut w = McWriter::new();
    w.u8(MAGIC).uuid(sender).byte_array(&sealed);
    w.finish()
}

/// What the client sends.
#[derive(Debug, Clone, PartialEq)]
pub enum Outbound {
    /// 20 ms of Opus, or none to say the speaker stopped.
    Mic {
        opus: Vec<u8>,
        sequence: i64,
        whispering: bool,
    },
    Authenticate,
    ConnectionCheck,
    KeepAlive,
    /// The server's ping, sent back unchanged.
    Pong {
        id: Uuid,
        timestamp: i64,
    },
}

impl Outbound {
    /// The packet id and body for `version`, given the secret's player id, key and nonce.
    pub fn encode(
        &self,
        version: Version,
        player: Uuid,
        key: &[u8; 16],
        nonce: Option<[u8; 16]>,
    ) -> (u8, Vec<u8>) {
        let mut w = McWriter::new();
        match self {
            Outbound::Mic {
                opus,
                sequence,
                whispering,
            } => {
                w.byte_array(opus).i64(*sequence).bool(*whispering);
                (MIC, w.finish())
            }
            Outbound::Authenticate => {
                if version == Version::V20 {
                    w.uuid(player).raw(key);
                }
                (AUTHENTICATE, w.finish())
            }
            Outbound::ConnectionCheck => {
                if version == Version::V21
                    && let Some(nonce) = nonce
                {
                    w.raw(&nonce);
                }
                (CONNECTION_CHECK, w.finish())
            }
            Outbound::KeepAlive => (KEEP_ALIVE, Vec::new()),
            Outbound::Pong { id, timestamp } => {
                w.uuid(*id).i64(*timestamp);
                (PING, w.finish())
            }
        }
    }
}

/// How a voice reached this client.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SoundKind {
    /// A nearby player: placed at that player.
    Player { distance: f32, whispering: bool },
    /// The player's group: not placed.
    Group,
    /// A fixed point in the world (a plugin's speaker).
    Location { at: [f64; 3], distance: f32 },
}

/// What the server sends.
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    Sound {
        /// Which stream this belongs to; one decoder each.
        channel: Uuid,
        sender: Uuid,
        /// Empty: the sender stopped talking.
        opus: Vec<u8>,
        sequence: i64,
        kind: SoundKind,
        category: Option<String>,
    },
    AuthenticateAck {
        nonce: Option<[u8; 16]>,
    },
    Ping {
        id: Uuid,
        timestamp: i64,
    },
    KeepAlive,
    ConnectionCheckAck,
}

fn flags_and_category(r: &mut McReader<'_>) -> Result<(u8, Option<String>), BufError> {
    let flags = r.u8()?;
    let category = if flags & 0x02 != 0 {
        Some(r.utf(16)?)
    } else {
        None
    };
    Ok((flags, category))
}

/// Read a datagram from the server.
pub fn decode_from_server(crypto: &Crypto, datagram: &[u8]) -> Result<Inbound, PacketError> {
    let mut r = McReader::new(datagram);
    if r.u8()? != MAGIC {
        return Err(PacketError::Magic);
    }
    let sealed = r.byte_array(MAX_DATAGRAM)?;
    let plain = crypto.open(&sealed)?;
    let mut r = McReader::new(&plain);
    let id = r.u8()?;
    Ok(match id {
        PLAYER_SOUND => {
            let channel = r.uuid()?;
            let sender = r.uuid()?;
            let opus = r.byte_array(MAX_OPUS)?;
            let sequence = r.i64()?;
            let distance = r.f32()?;
            let (flags, category) = flags_and_category(&mut r)?;
            Inbound::Sound {
                channel,
                sender,
                opus,
                sequence,
                kind: SoundKind::Player {
                    distance,
                    whispering: flags & 0x01 != 0,
                },
                category,
            }
        }
        GROUP_SOUND => {
            let channel = r.uuid()?;
            let sender = r.uuid()?;
            let opus = r.byte_array(MAX_OPUS)?;
            let sequence = r.i64()?;
            let (_, category) = flags_and_category(&mut r)?;
            Inbound::Sound {
                channel,
                sender,
                opus,
                sequence,
                kind: SoundKind::Group,
                category,
            }
        }
        LOCATION_SOUND => {
            let channel = r.uuid()?;
            let sender = r.uuid()?;
            let at = [r.f64()?, r.f64()?, r.f64()?];
            let opus = r.byte_array(MAX_OPUS)?;
            let sequence = r.i64()?;
            let distance = r.f32()?;
            let (_, category) = flags_and_category(&mut r)?;
            Inbound::Sound {
                channel,
                sender,
                opus,
                sequence,
                kind: SoundKind::Location { at, distance },
                category,
            }
        }
        AUTHENTICATE_ACK => {
            let nonce = if r.remaining() >= 16 {
                let mut n = [0; 16];
                n.copy_from_slice(r.take(16)?);
                Some(n)
            } else {
                None
            };
            Inbound::AuthenticateAck { nonce }
        }
        PING => Inbound::Ping {
            id: r.uuid()?,
            timestamp: r.i64()?,
        },
        KEEP_ALIVE => Inbound::KeepAlive,
        CONNECTION_CHECK_ACK => Inbound::ConnectionCheckAck,
        other => return Err(PacketError::Unknown(other)),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A server's datagram, as the server frames it: for tests only.
    pub(crate) fn server_datagram(crypto: &Crypto, id: u8, body: &[u8]) -> Vec<u8> {
        let mut plain = vec![id];
        plain.extend_from_slice(body);
        let mut w = McWriter::new();
        w.u8(MAGIC).byte_array(&crypto.seal(&plain));
        w.finish()
    }

    #[test]
    fn sealing_uses_a_fresh_iv_and_round_trips() {
        let c = Crypto::new(&[3; 16]);
        let a = c.seal(b"hello");
        let b = c.seal(b"hello");
        assert_ne!(a[..IV], b[..IV], "two packets must not share an IV");
        assert_eq!(a.len(), IV + 5 + 16);
        assert_eq!(c.open(&a).unwrap(), b"hello");
        let mut damaged = a.clone();
        damaged[IV] ^= 1;
        assert_eq!(c.open(&damaged), Err(PacketError::Decrypt));
        assert_eq!(Crypto::new(&[4; 16]).open(&a), Err(PacketError::Decrypt));
    }

    #[test]
    fn client_datagrams_carry_magic_sender_and_a_sealed_packet() {
        let c = Crypto::new(&[1; 16]);
        let (id, body) = Outbound::Mic {
            opus: vec![9, 9, 9],
            sequence: 5,
            whispering: true,
        }
        .encode(Version::V21, 0, &[1; 16], None);
        let datagram = frame_to_server(&c, 0x1234, id, &body);
        let mut r = McReader::new(&datagram);
        assert_eq!(r.u8(), Ok(0xFF));
        assert_eq!(r.uuid(), Ok(0x1234));
        let plain = c.open(&r.byte_array(MAX_DATAGRAM).unwrap()).unwrap();
        assert_eq!(plain[0], MIC);
        let mut p = McReader::new(&plain[1..]);
        assert_eq!(p.byte_array(MAX_OPUS), Ok(vec![9, 9, 9]));
        assert_eq!(p.i64(), Ok(5));
        assert_eq!(p.bool(), Ok(true));
    }

    #[test]
    fn handshake_packets_differ_by_version() {
        let key = [7; 16];
        let (_, v20) = Outbound::Authenticate.encode(Version::V20, 0xAB, &key, None);
        assert_eq!(v20.len(), 32);
        assert_eq!(&v20[16..], &key);
        let (_, v21) = Outbound::Authenticate.encode(Version::V21, 0xAB, &key, None);
        assert!(v21.is_empty());
        let (id, check) = Outbound::ConnectionCheck.encode(Version::V21, 0, &key, Some([5; 16]));
        assert_eq!((id, check), (CONNECTION_CHECK, vec![5; 16]));
        let (_, check) = Outbound::ConnectionCheck.encode(Version::V20, 0, &key, Some([5; 16]));
        assert!(check.is_empty());
    }

    #[test]
    fn server_packets_decode() {
        let c = Crypto::new(&[2; 16]);
        let mut w = McWriter::new();
        w.uuid(10)
            .uuid(11)
            .byte_array(&[1, 2])
            .i64(42)
            .raw(&20.0f32.to_be_bytes())
            .u8(0x03)
            .utf("music");
        let sound =
            decode_from_server(&c, &server_datagram(&c, PLAYER_SOUND, &w.finish())).unwrap();
        assert_eq!(
            sound,
            Inbound::Sound {
                channel: 10,
                sender: 11,
                opus: vec![1, 2],
                sequence: 42,
                kind: SoundKind::Player {
                    distance: 20.0,
                    whispering: true
                },
                category: Some("music".into()),
            }
        );
        let mut w = McWriter::new();
        w.uuid(1)
            .uuid(2)
            .raw(&1.0f64.to_be_bytes())
            .raw(&2.0f64.to_be_bytes())
            .raw(&3.0f64.to_be_bytes());
        w.byte_array(&[]).i64(0).raw(&8.0f32.to_be_bytes()).u8(0);
        let loc =
            decode_from_server(&c, &server_datagram(&c, LOCATION_SOUND, &w.finish())).unwrap();
        assert!(
            matches!(loc, Inbound::Sound { kind: SoundKind::Location { at: [1.0, 2.0, 3.0], .. }, ref opus, .. } if opus.is_empty())
        );
        let ack = decode_from_server(&c, &server_datagram(&c, AUTHENTICATE_ACK, &[6; 16])).unwrap();
        assert_eq!(
            ack,
            Inbound::AuthenticateAck {
                nonce: Some([6; 16])
            }
        );
        let ack = decode_from_server(&c, &server_datagram(&c, AUTHENTICATE_ACK, &[])).unwrap();
        assert_eq!(ack, Inbound::AuthenticateAck { nonce: None });
        assert_eq!(
            decode_from_server(&c, &server_datagram(&c, KEEP_ALIVE, &[])),
            Ok(Inbound::KeepAlive)
        );
        assert_eq!(
            decode_from_server(&c, &server_datagram(&c, 0x55, &[])),
            Err(PacketError::Unknown(0x55))
        );
        assert_eq!(
            decode_from_server(&c, &[0x00, 1, 2]),
            Err(PacketError::Magic)
        );
    }
}
