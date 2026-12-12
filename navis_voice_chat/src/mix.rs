//! Pure audio maths, kept apart so it can be unit-tested: where a voice sits in the stereo
//! field, how loud it is with distance, the microphone's level and gate, resampling, and the
//! small buffer that absorbs network jitter.

use std::collections::VecDeque;

/// Opus frames are 20 ms at 48 kHz, mono.
pub const RATE: u32 = 48_000;
pub const FRAME: usize = 960;

/// Left and right gain for a voice at `source`, heard by a listener at `listener` facing `yaw`
/// (degrees, the game's: 0 looks south, 90 west), fading to silence at `range` blocks.
/// Linear fade, equal-power pan; straight ahead or behind is centred.
pub fn spatial_gain(listener: [f64; 3], yaw: f32, source: [f64; 3], range: f64) -> (f32, f32) {
    let d = [
        source[0] - listener[0],
        source[1] - listener[1],
        source[2] - listener[2],
    ];
    let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let level = if range > 0.0 {
        (1.0 - distance / range).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let horizontal = (d[0] * d[0] + d[2] * d[2]).sqrt();
    let pan = if horizontal < 1e-6 {
        0.0
    } else {
        // The listener's right, level with the ground.
        let yaw = f64::from(yaw).to_radians();
        let right = [-yaw.cos(), -yaw.sin()];
        ((d[0] * right[0] + d[2] * right[1]) / horizontal).clamp(-1.0, 1.0)
    };
    let angle = (pan + 1.0) * std::f64::consts::FRAC_PI_4;
    // Equal power, scaled so a centred voice keeps full level in each ear.
    let l = angle.cos() * std::f64::consts::SQRT_2;
    let r = angle.sin() * std::f64::consts::SQRT_2;
    ((level * l.min(1.0)) as f32, (level * r.min(1.0)) as f32)
}

/// Root mean square level of `samples` in decibels full scale (-100 for silence).
pub fn level_db(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -100.0;
    }
    let mean = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    if mean <= 1e-10 {
        -100.0
    } else {
        (10.0 * mean.log10()).max(-100.0)
    }
}

/// Voice activation: opens when a frame is louder than the threshold and stays open a short
/// while after, so words aren't clipped between syllables.
pub struct Gate {
    /// Frames left open after the last loud one.
    hold: u32,
}

/// Frames the gate stays open after speech: 300 ms.
const HOLD_FRAMES: u32 = 15;

impl Gate {
    pub const fn new() -> Self {
        Self { hold: 0 }
    }

    /// Whether this frame is sent, given its level and the threshold (both dB).
    pub fn open(&mut self, level: f32, threshold: f32) -> bool {
        if level >= threshold {
            self.hold = HOLD_FRAMES;
            true
        } else if self.hold > 0 {
            self.hold -= 1;
            true
        } else {
            false
        }
    }
}

/// Linear resampler from one rate to another, one channel, carrying its position across calls.
pub struct Resampler {
    step: f64,
    pos: f64,
    last: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self {
            step: f64::from(from) / f64::from(to),
            pos: 0.0,
            last: 0.0,
        }
    }

    /// Resample `input` (at the source rate), appending to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if (self.step - 1.0).abs() < 1e-9 {
            out.extend_from_slice(input);
            return;
        }
        // `pos` is measured from this call's first sample; -1 stands for the previous call's
        // last one, so output between two calls interpolates across the boundary.
        let len = input.len() as isize;
        while (self.pos.floor() as isize) + 1 < len {
            let i = self.pos.floor() as isize;
            let t = (self.pos - i as f64) as f32;
            let a = if i < 0 { self.last } else { input[i as usize] };
            let b = input[(i + 1) as usize];
            out.push(a + (b - a) * t);
            self.pos += self.step;
        }
        self.pos -= len as f64;
        if let Some(&l) = input.last() {
            self.last = l;
        }
    }
}

/// Decoded audio waiting to be played for one speaker. Starts playing once a little has
/// queued, so late packets don't cause gaps, and starts over after running dry.
pub struct Jitter {
    samples: VecDeque<f32>,
    playing: bool,
}

/// Queued before a voice starts: 60 ms.
const PREBUFFER: usize = FRAME * 3;
/// The most kept; older audio is dropped so a voice never drifts far behind: 400 ms.
const MAX_QUEUED: usize = FRAME * 20;

impl Jitter {
    pub fn new() -> Self {
        Self {
            samples: VecDeque::new(),
            playing: false,
        }
    }

    pub fn push(&mut self, frame: &[f32]) {
        self.samples.extend(frame.iter().copied());
        let over = self.samples.len().saturating_sub(MAX_QUEUED);
        self.samples.drain(..over);
        if self.samples.len() >= PREBUFFER {
            self.playing = true;
        }
    }

    /// The next sample, or silence while buffering.
    pub fn pop(&mut self) -> f32 {
        if !self.playing {
            return 0.0;
        }
        match self.samples.pop_front() {
            Some(s) => s,
            None => {
                self.playing = false;
                0.0
            }
        }
    }

    /// Whether anything is left to play or still filling.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Play what's left even if it's short: the speaker stopped.
    pub fn flush(&mut self) {
        if !self.samples.is_empty() {
            self.playing = true;
        }
    }
}

impl Default for Jitter {
    fn default() -> Self {
        Self::new()
    }
}

/// Mix `channels`-wide device frames down to mono.
pub fn downmix(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    let channels = channels.max(1);
    for frame in input.chunks_exact(channels) {
        out.push(frame.iter().sum::<f32>() / channels as f32);
    }
}

/// A soft limit so a few loud voices together don't clip harshly.
pub fn soft_clip(x: f32) -> f32 {
    if x.abs() <= 0.8 {
        x
    } else {
        x.signum() * (0.8 + 0.2 * ((x.abs() - 0.8) / 0.2).tanh())
    }
}

/// Noise suppression for the microphone: RNNoise's network (through `nnnoiseless`) on each
/// 10 ms half of a 20 ms frame. It holds back one half-frame, 10 ms, so voice comes out that
/// much later.
pub struct Denoiser {
    state: Box<nnnoiseless::DenoiseState<'static>>,
    input: Vec<f32>,
    output: Vec<f32>,
}

impl Denoiser {
    pub fn new() -> Self {
        Self {
            state: nnnoiseless::DenoiseState::new(),
            input: vec![0.0; nnnoiseless::DenoiseState::FRAME_SIZE],
            output: vec![0.0; nnnoiseless::DenoiseState::FRAME_SIZE],
        }
    }

    /// Clean `frame` (samples from -1 to 1) in place.
    pub fn process(&mut self, frame: &mut [f32]) {
        let n = nnnoiseless::DenoiseState::FRAME_SIZE;
        for part in frame.chunks_mut(n) {
            if part.len() != n {
                continue;
            }
            // The network works on samples in 16-bit range.
            for (dst, src) in self.input.iter_mut().zip(part.iter()) {
                *dst = *src * 32768.0;
            }
            self.state.process_frame(&mut self.output, &self.input);
            for (dst, src) in part.iter_mut().zip(self.output.iter()) {
                *dst = (*src / 32768.0).clamp(-1.0, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_pan_to_the_side_they_are_on() {
        let me = [0.0, 64.0, 0.0];
        // Facing south (+Z): west (-X... no: right is -X) is right, so +X is left.
        let (l, r) = spatial_gain(me, 0.0, [-5.0, 64.0, 0.0], 48.0);
        assert!(r > 0.8 && l < 0.1, "right side: {l} {r}");
        let (l, r) = spatial_gain(me, 0.0, [5.0, 64.0, 0.0], 48.0);
        assert!(l > 0.8 && r < 0.1, "left side: {l} {r}");
        let (l, r) = spatial_gain(me, 0.0, [0.0, 64.0, 10.0], 48.0);
        assert!((l - r).abs() < 1e-5 && l > 0.7, "ahead: {l} {r}");
        // Turned to face west, the voice to the south is now on the left.
        let (l, r) = spatial_gain(me, 90.0, [0.0, 64.0, 10.0], 48.0);
        assert!(l > r);
    }

    #[test]
    fn voices_fade_with_distance() {
        let me = [0.0; 3];
        let near = spatial_gain(me, 0.0, [0.0, 0.0, 1.0], 48.0);
        let far = spatial_gain(me, 0.0, [0.0, 0.0, 40.0], 48.0);
        let out = spatial_gain(me, 0.0, [0.0, 0.0, 60.0], 48.0);
        assert!(near.0 > far.0 && far.0 > 0.0);
        assert_eq!(out, (0.0, 0.0));
        assert_eq!(spatial_gain(me, 0.0, me, 48.0), (1.0, 1.0));
    }

    #[test]
    fn levels_and_the_gate() {
        assert_eq!(level_db(&[0.0; 10]), -100.0);
        assert!((level_db(&[1.0; 10])).abs() < 1e-4);
        assert!((level_db(&[0.1; 10]) + 20.0).abs() < 1e-3);
        let mut g = Gate::new();
        assert!(!g.open(-60.0, -40.0));
        assert!(g.open(-30.0, -40.0));
        for _ in 0..HOLD_FRAMES {
            assert!(g.open(-60.0, -40.0));
        }
        assert!(!g.open(-60.0, -40.0));
    }

    #[test]
    fn resampling_keeps_the_rate_ratio_across_calls() {
        let mut r = Resampler::new(44_100, 48_000);
        let mut out = Vec::new();
        for _ in 0..100 {
            r.process(&[0.5; 441], &mut out);
        }
        // 44 100 samples in, about 48 000 out.
        assert!((out.len() as i64 - 48_000).abs() <= 2, "{}", out.len());
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-6));
        let mut same = Resampler::new(48_000, 48_000);
        let mut out = Vec::new();
        same.process(&[1.0, 2.0], &mut out);
        assert_eq!(out, vec![1.0, 2.0]);
    }

    #[test]
    fn the_jitter_buffer_waits_then_plays_then_starts_over() {
        let mut j = Jitter::new();
        j.push(&[1.0; FRAME]);
        assert_eq!(j.pop(), 0.0, "still buffering");
        j.push(&[1.0; FRAME]);
        j.push(&[1.0; FRAME]);
        assert_eq!(j.pop(), 1.0);
        for _ in 1..PREBUFFER {
            j.pop();
        }
        assert_eq!(j.pop(), 0.0, "ran dry");
        j.push(&[2.0; FRAME]);
        j.flush();
        assert_eq!(j.pop(), 2.0, "a flushed tail plays even if short");
        let mut big = Jitter::new();
        for _ in 0..50 {
            big.push(&[0.0; FRAME]);
        }
        assert_eq!(big.samples.len(), MAX_QUEUED);
    }

    #[test]
    fn downmix_and_clip() {
        let mut out = Vec::new();
        downmix(&[1.0, 0.0, 0.5, 0.5], 2, &mut out);
        assert_eq!(out, vec![0.5, 0.5]);
        assert_eq!(soft_clip(0.5), 0.5);
        assert!(soft_clip(3.0) <= 1.0 && soft_clip(3.0) > 0.95);
        assert!(soft_clip(-3.0) >= -1.0);
    }

    #[test]
    fn the_denoiser_quiets_steady_noise() {
        let mut d = Denoiser::new();
        // Quiet background hiss (about -59 dB, a fan or room), 6 seconds of it: the filter
        // takes a few seconds to learn the noise.
        let mut seed: u32 = 1;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * 0.002
        };
        let mut before = 0.0;
        let mut after = 0.0;
        for i in 0..300 {
            let mut frame: Vec<f32> = (0..FRAME).map(|_| noise()).collect();
            let level = level_db(&frame);
            d.process(&mut frame);
            if i >= 250 {
                before += level;
                after += level_db(&frame);
            }
        }
        // At least 20 dB quieter on average over the last second.
        assert!(after < before - 50.0 * 20.0, "noise {before} -> {after}");
    }
}
