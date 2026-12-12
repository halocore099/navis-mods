//! The running voice client: state shared between the game's hooks and the mod's own threads,
//! and the network thread that keeps the voice connection and decodes what it hears.

use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rusty_opus::OpusDecoder;

use crate::buf::Uuid;
use crate::mix::{FRAME, Jitter, RATE};
use crate::proto::{Codec, Secret};
use crate::udp::{self, Crypto, Inbound, Outbound, SoundKind};

/// What the player chose, read by the audio threads.
#[derive(Clone, Debug)]
pub struct Control {
    pub push_to_talk: bool,
    /// The push-to-talk key is held.
    pub ptt_held: bool,
    pub whisper_held: bool,
    pub threshold_db: f32,
    pub mic_gain: f32,
    pub volume: f32,
    pub muted: bool,
    pub deafened: bool,
    /// Noise suppression on the microphone.
    pub denoise: bool,
    pub codec: Codec,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            push_to_talk: true,
            ptt_held: false,
            whisper_held: false,
            threshold_db: -40.0,
            mic_gain: 1.0,
            volume: 1.0,
            muted: false,
            deafened: false,
            denoise: true,
            codec: Codec::Voip,
            input_device: None,
            output_device: None,
        }
    }
}

/// One voice being heard.
pub struct Speaker {
    pub sender: Uuid,
    pub kind: SoundKind,
    pub jitter: Jitter,
    /// Left and right gain, set each tick from where the sender is and the volume chosen for
    /// them (zero when muted).
    pub gain: (f32, f32),
    pub last_heard: Instant,
}

/// Shared by the hooks, the network thread and the audio threads.
pub struct Shared {
    pub stop: AtomicBool,
    pub control: Mutex<Control>,
    /// Voices by stream (the sender's UUID for a player).
    pub speakers: Mutex<HashMap<Uuid, Speaker>>,
    /// The microphone's level in dB, as f32 bits, for the panel's meter.
    pub mic_level: AtomicU32,
    /// The microphone is being sent right now.
    pub sending: AtomicBool,
    /// The voice connection is up.
    pub connected: AtomicBool,
    /// Set when a device choice changed, so the audio thread reopens its streams.
    pub devices_changed: AtomicBool,
    /// Why audio could not start, for the panel.
    pub audio_error: Mutex<Option<String>>,
}

impl Shared {
    pub fn new(control: Control) -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            control: Mutex::new(control),
            speakers: Mutex::new(HashMap::new()),
            mic_level: AtomicU32::new((-100.0f32).to_bits()),
            sending: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            devices_changed: AtomicBool::new(false),
            audio_error: Mutex::new(None),
        })
    }

    pub fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn speakers(&self) -> MutexGuard<'_, HashMap<Uuid, Speaker>> {
        self.speakers.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn mic_level(&self) -> f32 {
        f32::from_bits(self.mic_level.load(Ordering::Relaxed))
    }
}

/// A running voice connection: its network thread and the sender for microphone packets.
pub struct Session {
    pub shared: Arc<Shared>,
    pub mic: Sender<Outbound>,
    network: Option<JoinHandle<()>>,
}

impl Session {
    /// Open the voice connection to `host`:`port` with `secret`, on a thread of its own.
    pub fn start(shared: Arc<Shared>, secret: Secret, host: String, port: u16) -> Self {
        let (tx, rx) = mpsc::channel();
        let net_shared = shared.clone();
        let network = thread::Builder::new()
            .name("navis_voice_chat-net".into())
            .spawn(move || {
                if let Err(e) = run_network(&net_shared, &secret, &host, port, &rx) {
                    log::warn!("Navi's Voice Chat: voice connection ended: {e}");
                }
                net_shared.connected.store(false, Ordering::Relaxed);
            })
            .ok();
        Self {
            shared,
            mic: tx,
            network,
        }
    }

    pub fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.network.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One decoder per stream, with the sequence number it expects next.
struct Stream {
    decoder: OpusDecoder,
    next: Option<i64>,
}

/// Lost frames filled in by concealment before giving up on a gap.
const MAX_CONCEALED: i64 = 3;

fn resolve(host: &str, port: u16) -> std::io::Result<SocketAddr> {
    (host, port).to_socket_addrs()?.next().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no address for the voice server",
        )
    })
}

enum Phase {
    Authenticating,
    Checking(Option<[u8; 16]>),
    Connected,
}

fn run_network(
    shared: &Shared,
    secret: &Secret,
    host: &str,
    port: u16,
    mic: &Receiver<Outbound>,
) -> std::io::Result<()> {
    let addr = resolve(host, port)?;
    let bind: SocketAddr = if addr.is_ipv6() {
        "[::]:0".parse().expect("valid")
    } else {
        "0.0.0.0:0".parse().expect("valid")
    };
    let socket = UdpSocket::bind(bind)?;
    socket.connect(addr)?;
    socket.set_read_timeout(Some(Duration::from_millis(5)))?;
    let crypto = Crypto::new(&secret.key);
    let send = |packet: &Outbound, nonce: Option<[u8; 16]>| {
        let (id, body) = packet.encode(secret.version, secret.player, &secret.key, nonce);
        let datagram = udp::frame_to_server(&crypto, secret.connection_id, id, &body);
        let _ = socket.send(&datagram);
    };

    let mut phase = Phase::Authenticating;
    let mut last_try = Instant::now() - Duration::from_secs(10);
    let mut last_from_server = Instant::now();
    let timeout = Duration::from_millis(u64::from(secret.keep_alive_ms) * 10);
    let mut streams: HashMap<Uuid, Stream> = HashMap::new();
    let mut buf = vec![0u8; udp::MAX_DATAGRAM];
    let mut pcm = vec![0f32; FRAME];

    while !shared.stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        match phase {
            Phase::Authenticating if now.duration_since(last_try) >= Duration::from_secs(1) => {
                send(&Outbound::Authenticate, None);
                last_try = now;
            }
            Phase::Checking(nonce) if now.duration_since(last_try) >= Duration::from_secs(1) => {
                send(&Outbound::ConnectionCheck, nonce);
                last_try = now;
            }
            Phase::Connected if now.duration_since(last_from_server) > timeout => {
                // The server went quiet: start over.
                shared.connected.store(false, Ordering::Relaxed);
                phase = Phase::Authenticating;
                streams.clear();
            }
            _ => {}
        }

        // Microphone packets from the audio side, sent once connected.
        while let Ok(packet) = mic.try_recv() {
            if matches!(phase, Phase::Connected) {
                send(&packet, None);
            }
        }

        let n = match socket.recv(&mut buf) {
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            // An ICMP "unreachable" from a previous send; keep trying.
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => continue,
            Err(e) => return Err(e),
        };
        let Ok(packet) = udp::decode_from_server(&crypto, &buf[..n]) else {
            continue;
        };
        last_from_server = Instant::now();
        match packet {
            Inbound::AuthenticateAck { nonce } => {
                if matches!(phase, Phase::Authenticating) {
                    phase = Phase::Checking(nonce);
                    last_try = Instant::now() - Duration::from_secs(10);
                }
            }
            Inbound::ConnectionCheckAck => {
                if !matches!(phase, Phase::Connected) {
                    phase = Phase::Connected;
                    shared.connected.store(true, Ordering::Relaxed);
                    log::info!("Navi's Voice Chat: connected to the voice server");
                }
            }
            Inbound::Ping { id, timestamp } => send(&Outbound::Pong { id, timestamp }, None),
            Inbound::KeepAlive => send(&Outbound::KeepAlive, None),
            Inbound::Sound {
                channel,
                sender,
                opus,
                sequence,
                kind,
                ..
            } => {
                if shared.control().deafened {
                    continue;
                }
                hear(
                    shared,
                    &mut streams,
                    channel,
                    sender,
                    kind,
                    &opus,
                    sequence,
                    &mut pcm,
                );
            }
        }
    }
    Ok(())
}

/// Decode one voice packet into its speaker's buffer: concealment for a short gap, a reset
/// when the speaker stops (an empty packet).
#[allow(clippy::too_many_arguments)]
fn hear(
    shared: &Shared,
    streams: &mut HashMap<Uuid, Stream>,
    channel: Uuid,
    sender: Uuid,
    kind: SoundKind,
    opus: &[u8],
    sequence: i64,
    pcm: &mut [f32],
) {
    let stream = match streams.entry(channel) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => match OpusDecoder::new(RATE as i32, 1) {
            Ok(decoder) => e.insert(Stream {
                decoder,
                next: None,
            }),
            Err(_) => return,
        },
    };
    let mut frames: Vec<Vec<f32>> = Vec::new();
    if opus.is_empty() {
        // Stopped talking: play what's queued, and decode the next words fresh.
        stream.next = None;
        if let Ok(decoder) = OpusDecoder::new(RATE as i32, 1) {
            stream.decoder = decoder;
        }
        if let Some(s) = shared.speakers().get_mut(&channel) {
            s.jitter.flush();
        }
        return;
    }
    if let Some(expected) = stream.next {
        if sequence < expected {
            return; // Late: already concealed or played.
        }
        let lost = (sequence - expected).min(MAX_CONCEALED);
        for i in 0..lost {
            // The last missing frame can come back from this packet's FEC.
            let ok = if i == lost - 1 {
                stream.decoder.decode_fec(opus, FRAME, pcm)
            } else {
                stream.decoder.decode(&[], FRAME, pcm)
            };
            if ok.is_ok() {
                frames.push(pcm.to_vec());
            }
        }
    }
    if let Ok(n) = stream.decoder.decode(opus, FRAME, pcm) {
        frames.push(pcm[..n.min(pcm.len())].to_vec());
    }
    stream.next = Some(sequence + 1);

    let mut speakers = shared.speakers();
    let speaker = speakers.entry(channel).or_insert_with(|| Speaker {
        sender,
        kind,
        jitter: Jitter::new(),
        gain: (1.0, 1.0),
        last_heard: Instant::now(),
    });
    speaker.kind = kind;
    speaker.last_heard = Instant::now();
    for frame in &frames {
        speaker.jitter.push(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buf::{McReader, McWriter};
    use crate::proto::Version;
    use crate::udp::tests::server_datagram;
    use rusty_opus::{Application, OpusEncoder};

    /// What a client datagram holds: the sender id, the packet id and body.
    fn read_client(crypto: &Crypto, datagram: &[u8]) -> (Uuid, u8, Vec<u8>) {
        let mut r = McReader::new(datagram);
        assert_eq!(r.u8(), Ok(0xFF));
        let sender = r.uuid().unwrap();
        let plain = crypto
            .open(&r.byte_array(udp::MAX_DATAGRAM).unwrap())
            .unwrap();
        (sender, plain[0], plain[1..].to_vec())
    }

    /// A whole voice connection against a fake voice server on this machine: the v21
    /// handshake, a voice heard, a microphone packet sent.
    #[test]
    fn a_voice_connection_runs_against_a_local_server() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let port = server.local_addr().unwrap().port();
        let key = [0x42; 16];
        let secret = Secret {
            version: Version::V21,
            key,
            connection_id: 0xC0FFEE,
            port,
            player: 0xBEEF,
            codec: Codec::Voip,
            mtu: 1275,
            distance: 48.0,
            keep_alive_ms: 1000,
            groups: false,
            voice_host: String::new(),
            allow_recording: false,
        };
        let shared = Shared::new(Control::default());
        let session = Session::start(shared.clone(), secret, "127.0.0.1".into(), port);
        let crypto = Crypto::new(&key);
        let mut buf = vec![0u8; udp::MAX_DATAGRAM];

        // Authenticate arrives under the connection id; answer with a nonce.
        let (n, client) = server.recv_from(&mut buf).unwrap();
        let (sender, id, body) = read_client(&crypto, &buf[..n]);
        assert_eq!((sender, id), (0xC0FFEE, 0x05));
        assert!(body.is_empty(), "v21 authenticate is empty");
        server
            .send_to(&server_datagram(&crypto, 0x06, &[9; 16]), client)
            .unwrap();

        // The connection check must echo that nonce.
        let (sender, id, body) = loop {
            let (n, _) = server.recv_from(&mut buf).unwrap();
            let packet = read_client(&crypto, &buf[..n]);
            if packet.1 != 0x05 {
                break packet;
            }
        };
        assert_eq!((sender, id, body), (0xC0FFEE, 0x09, vec![9; 16]));
        server
            .send_to(&server_datagram(&crypto, 0x0A, &[]), client)
            .unwrap();

        // Five frames of a tone from another player.
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Voip).unwrap();
        let tone: Vec<f32> = (0..FRAME).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let mut packet = vec![0u8; udp::MAX_OPUS];
        for seq in 0..5i64 {
            let n = encoder.encode(&tone, FRAME, &mut packet).unwrap();
            let mut w = McWriter::new();
            w.uuid(0xA1)
                .uuid(0xA1)
                .byte_array(&packet[..n])
                .i64(seq)
                .raw(&48.0f32.to_be_bytes())
                .u8(0);
            server
                .send_to(&server_datagram(&crypto, 0x02, &w.finish()), client)
                .unwrap();
        }

        // The client hears it and is connected.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let heard = shared
                .speakers()
                .get(&0xA1)
                .is_some_and(|s| !s.jitter.is_empty());
            if heard && shared.connected.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(shared.connected.load(Ordering::Relaxed), "connected");
        assert!(
            shared
                .speakers()
                .get(&0xA1)
                .is_some_and(|s| s.sender == 0xA1 && !s.jitter.is_empty()),
            "heard"
        );

        // A microphone packet goes out sealed under the connection id.
        session
            .mic
            .send(Outbound::Mic {
                opus: vec![1, 2, 3],
                sequence: 7,
                whispering: false,
            })
            .unwrap();
        let (sender, id, body) = loop {
            let (n, _) = server.recv_from(&mut buf).unwrap();
            let packet = read_client(&crypto, &buf[..n]);
            if packet.1 == 0x01 {
                break packet;
            }
        };
        assert_eq!((sender, id), (0xC0FFEE, 0x01));
        let mut r = McReader::new(&body);
        assert_eq!(r.byte_array(udp::MAX_OPUS), Ok(vec![1, 2, 3]));
        assert_eq!(r.i64(), Ok(7));
        drop(session);
    }
}
