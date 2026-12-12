//! Sound devices: the microphone stream (resampled to 48 kHz mono and encoded to Opus on a
//! thread of its own) and the speaker stream (every voice mixed with its left/right gain).
//! The streams are the mod's own, opened with the same audio crate and version the game uses.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use rusty_opus::{Application, OpusEncoder};

use crate::engine::Shared;
use crate::mix::{self, Denoiser, FRAME, Gate, RATE, Resampler};
use crate::proto::Codec;
use crate::udp::{MAX_OPUS, Outbound};

/// Microphone audio waiting to be encoded, at 48 kHz mono.
type MicBuffer = Arc<Mutex<VecDeque<f32>>>;

/// The names of the microphones and speakers the system offers.
pub fn device_names() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|d| d.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|d| d.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    (inputs, outputs)
}

fn pick(devices: impl Iterator<Item = cpal::Device>, name: Option<&str>) -> Option<cpal::Device> {
    let name = name?;
    devices
        .into_iter()
        .find(|d| d.name().ok().as_deref() == Some(name))
}

/// The audio threads of one voice connection.
pub struct Audio {
    device: Option<JoinHandle<()>>,
    encoder: Option<JoinHandle<()>>,
}

impl Audio {
    /// Open the devices and start encoding; microphone packets go to `mic`.
    pub fn start(shared: Arc<Shared>, mic: Sender<Outbound>) -> Self {
        let buffer: MicBuffer = Arc::new(Mutex::new(VecDeque::new()));
        let device = {
            let shared = shared.clone();
            let buffer = buffer.clone();
            thread::Builder::new()
                .name("navis_voice_chat-audio".into())
                .spawn(move || run_devices(&shared, &buffer))
                .ok()
        };
        let encoder = thread::Builder::new()
            .name("navis_voice_chat-mic".into())
            .spawn(move || run_encoder(&shared, &buffer, &mic))
            .ok();
        Self { device, encoder }
    }

    pub fn stop(&mut self) {
        for handle in [self.device.take(), self.encoder.take()]
            .into_iter()
            .flatten()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Keep the streams open; reopen them when the chosen devices change.
fn run_devices(shared: &Arc<Shared>, buffer: &MicBuffer) {
    while !shared.stop.load(Ordering::Relaxed) {
        shared.devices_changed.store(false, Ordering::Relaxed);
        let streams = open_streams(shared, buffer);
        match &streams {
            Ok(_) => *shared.audio_error.lock().unwrap_or_else(|p| p.into_inner()) = None,
            Err(e) => {
                log::warn!("Navi's Voice Chat: sound devices: {e}");
                *shared.audio_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.clone());
            }
        }
        // Hold the streams until a stop or a device change; retry a failure every few seconds.
        let started = Instant::now();
        while !shared.stop.load(Ordering::Relaxed)
            && !shared.devices_changed.load(Ordering::Relaxed)
            && (streams.is_ok() || started.elapsed() < Duration::from_secs(5))
        {
            thread::sleep(Duration::from_millis(50));
        }
        drop(streams);
    }
}

fn open_streams(shared: &Arc<Shared>, buffer: &MicBuffer) -> Result<(Stream, Stream), String> {
    let host = cpal::default_host();
    let (input_name, output_name) = {
        let c = shared.control();
        (c.input_device.clone(), c.output_device.clone())
    };
    let input = pick(
        host.input_devices().map_err(|e| e.to_string())?,
        input_name.as_deref(),
    )
    .or_else(|| host.default_input_device())
    .ok_or("no microphone found")?;
    let output = pick(
        host.output_devices().map_err(|e| e.to_string())?,
        output_name.as_deref(),
    )
    .or_else(|| host.default_output_device())
    .ok_or("no speakers found")?;
    let mic = open_input(&input, buffer.clone()).map_err(|e| format!("microphone: {e}"))?;
    let speakers = open_output(&output, shared.clone()).map_err(|e| format!("speakers: {e}"))?;
    mic.play().map_err(|e| e.to_string())?;
    speakers.play().map_err(|e| e.to_string())?;
    Ok((mic, speakers))
}

fn open_input(device: &cpal::Device, buffer: MicBuffer) -> Result<Stream, String> {
    let config = device.default_input_config().map_err(|e| e.to_string())?;
    let format = config.sample_format();
    let config: cpal::StreamConfig = config.into();
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    match format {
        SampleFormat::F32 => input_stream::<f32>(device, &config, channels, rate, buffer),
        SampleFormat::I16 => input_stream::<i16>(device, &config, channels, rate, buffer),
        SampleFormat::U16 => input_stream::<u16>(device, &config, channels, rate, buffer),
        SampleFormat::I32 => input_stream::<i32>(device, &config, channels, rate, buffer),
        other => Err(format!("unsupported microphone format {other}")),
    }
}

fn input_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    rate: u32,
    buffer: MicBuffer,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut resampler = Resampler::new(rate, RATE);
    let mut floats = Vec::new();
    let mut mono = Vec::new();
    let mut resampled = Vec::new();
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                floats.clear();
                floats.extend(data.iter().map(|s| s.to_sample::<f32>()));
                mono.clear();
                mix::downmix(&floats, channels, &mut mono);
                resampled.clear();
                resampler.process(&mono, &mut resampled);
                let mut queue = buffer.lock().unwrap_or_else(|p| p.into_inner());
                queue.extend(resampled.iter().copied());
                // Never more than half a second behind.
                let over = queue.len().saturating_sub(RATE as usize / 2);
                queue.drain(..over);
            },
            |e| log::warn!("Navi's Voice Chat: microphone: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

fn open_output(device: &cpal::Device, shared: Arc<Shared>) -> Result<Stream, String> {
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let format = config.sample_format();
    let config: cpal::StreamConfig = config.into();
    match format {
        SampleFormat::F32 => output_stream::<f32>(device, &config, shared),
        SampleFormat::I16 => output_stream::<i16>(device, &config, shared),
        SampleFormat::U16 => output_stream::<u16>(device, &config, shared),
        SampleFormat::I32 => output_stream::<i32>(device, &config, shared),
        other => Err(format!("unsupported speaker format {other}")),
    }
}

fn output_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    let mut left = Resampler::new(RATE, rate);
    let mut right = Resampler::new(RATE, rate);
    let mut fifo: VecDeque<(f32, f32)> = VecDeque::new();
    let mut l48 = vec![0f32; FRAME];
    let mut r48 = vec![0f32; FRAME];
    let mut lout = Vec::new();
    let mut rout = Vec::new();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let frames = data.len() / channels.max(1);
                while fifo.len() < frames {
                    mix_frame(&shared, &mut l48, &mut r48);
                    lout.clear();
                    rout.clear();
                    left.process(&l48, &mut lout);
                    right.process(&r48, &mut rout);
                    fifo.extend(lout.iter().copied().zip(rout.iter().copied()));
                }
                for frame in data.chunks_mut(channels.max(1)) {
                    let (l, r) = fifo.pop_front().unwrap_or((0.0, 0.0));
                    for (i, out) in frame.iter_mut().enumerate() {
                        let v = match (channels, i % 2) {
                            (1, _) => (l + r) * 0.5,
                            (_, 0) => l,
                            _ => r,
                        };
                        *out = T::from_sample(v);
                    }
                }
            },
            |e| log::warn!("Navi's Voice Chat: speakers: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// 20 ms of every voice, mixed, at 48 kHz.
fn mix_frame(shared: &Shared, l: &mut [f32], r: &mut [f32]) {
    l.fill(0.0);
    r.fill(0.0);
    let (volume, deafened) = {
        let c = shared.control();
        (c.volume, c.deafened)
    };
    let mut speakers = shared.speakers();
    for speaker in speakers.values_mut() {
        let (gl, gr) = speaker.gain;
        for i in 0..l.len() {
            let s = speaker.jitter.pop();
            l[i] += s * gl;
            r[i] += s * gr;
        }
    }
    drop(speakers);
    let volume = if deafened { 0.0 } else { volume };
    for v in l.iter_mut().chain(r.iter_mut()) {
        *v = mix::soft_clip(*v * volume);
    }
}

/// Take 20 ms frames from the microphone, measure, gate and encode them.
fn run_encoder(shared: &Shared, buffer: &MicBuffer, mic: &Sender<Outbound>) {
    let mut encoder: Option<(Codec, OpusEncoder)> = None;
    let mut gate = Gate::new();
    let mut denoiser: Option<Denoiser> = None;
    let mut sequence: i64 = 0;
    let mut was_sending = false;
    let mut frame = vec![0f32; FRAME];
    let mut packet = vec![0u8; MAX_OPUS];
    while !shared.stop.load(Ordering::Relaxed) {
        let ready = {
            let mut queue = buffer.lock().unwrap_or_else(|p| p.into_inner());
            if queue.len() >= FRAME {
                for (dst, src) in frame.iter_mut().zip(queue.drain(..FRAME)) {
                    *dst = src;
                }
                true
            } else {
                false
            }
        };
        if !ready {
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        let control = shared.control().clone();
        for s in frame.iter_mut() {
            *s = (*s * control.mic_gain).clamp(-1.0, 1.0);
        }
        // Noise suppression first, so the meter and voice activation see the cleaned voice.
        if control.denoise {
            denoiser
                .get_or_insert_with(Denoiser::new)
                .process(&mut frame);
        } else {
            denoiser = None;
        }
        let level = mix::level_db(&frame);
        shared.mic_level.store(level.to_bits(), Ordering::Relaxed);
        let open = if control.push_to_talk {
            control.ptt_held || control.whisper_held
        } else {
            gate.open(level, control.threshold_db)
        };
        let send =
            open && !control.muted && !control.deafened && shared.connected.load(Ordering::Relaxed);
        shared.sending.store(send, Ordering::Relaxed);
        if send {
            if encoder
                .as_ref()
                .is_none_or(|(codec, _)| *codec != control.codec)
            {
                encoder = new_encoder(control.codec).map(|e| (control.codec, e));
            }
            if let Some((_, enc)) = encoder.as_mut()
                && let Ok(n) = enc.encode(&frame, FRAME, &mut packet)
            {
                let _ = mic.send(Outbound::Mic {
                    opus: packet[..n].to_vec(),
                    sequence,
                    whispering: control.whisper_held,
                });
                sequence += 1;
            }
        } else if was_sending {
            // Tell listeners the words ended.
            let _ = mic.send(Outbound::Mic {
                opus: Vec::new(),
                sequence,
                whispering: false,
            });
            sequence += 1;
            // Start the next words with a fresh encoder.
            encoder = None;
        }
        was_sending = send;
    }
}

fn new_encoder(codec: Codec) -> Option<OpusEncoder> {
    let application = match codec {
        Codec::Voip => Application::Voip,
        Codec::Audio => Application::Audio,
        Codec::LowDelay => Application::RestrictedLowDelay,
    };
    let mut encoder = OpusEncoder::new(RATE as i32, 1, application).ok()?;
    encoder.use_inband_fec = true;
    encoder.packet_loss_perc = 5;
    Some(encoder)
}
