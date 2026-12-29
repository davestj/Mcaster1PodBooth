// SPDX-License-Identifier: GPL-3.0-or-later
//! What makes a voice sound better: less rumble, less noise, an even level.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use podbooth_core::Voice;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex32};

/// Mean level that evened out voices have, in dBFS. The finished file gets its loudness later.
pub const TARGET: f32 = -20.0;
/// A voice has to stand out this much from the noise, in dB, or we can't tell one from the other.
const APART: f32 = 10.0;
/// Hertz. Below it there is no voice, only footsteps, wind and bumped tables.
const RUMBLE: f32 = 80.0;

/// Samples that are looked at together: about 40 ms.
pub fn window(rate: u32) -> usize {
    (rate as usize / 25).next_power_of_two()
}

fn shape(n: usize) -> Vec<f32> {
    (0..n).map(|i| (0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).sqrt()).collect()
}

/// What is known about a recording before it is changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    /// Power of the noise for each frequency. Empty if it can't be told from the voice.
    noise: Vec<f32>,
    /// Level of the voice in dBFS.
    voice: Option<f32>,
    /// The same, but a guess if there is no telling.
    pub level: Option<f32>,
}

impl Profile {
    /// From samples of the recording, each [`window`] long and from all over it.
    pub fn new(windows: &[Vec<f32>]) -> Self {
        let Some(n) = windows.first().map(Vec::len) else { return Self::default() };
        let power = |w: &[f32]| w.iter().map(|s| s * s).sum::<f32>() / n as f32;
        // Digital silence is no noise, but a microphone that was off.
        let mut sorted: Vec<(f32, &Vec<f32>)> = windows.iter().map(|w| (power(w), w)).filter(|(p, _)| *p > 1e-11).collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        if sorted.is_empty() {
            return Self::default();
        }
        let quiet = &sorted[..sorted.len().div_ceil(10)];
        let db = |p: f32| 10.0 * p.log10();
        let voice = db(sorted[(sorted.len() - 1) * 9 / 10].0);
        let ground = db(quiet.iter().map(|(p, _)| p).sum::<f32>() / quiet.len() as f32);
        if voice - ground < APART {
            return Self { level: Some(voice), ..Self::default() };
        }
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        let (mut input, mut bins) = (fft.make_input_vec(), fft.make_output_vec());
        let shape = shape(n);
        let mut noise = vec![0.0; bins.len()];
        for (_, w) in quiet {
            input.iter_mut().zip(*w).zip(&shape).for_each(|((i, s), h)| *i = s * h);
            if fft.process(&mut input, &mut bins).is_ok() {
                noise.iter_mut().zip(&bins).for_each(|(n, b)| *n += b.norm_sqr() / quiet.len() as f32);
            }
        }
        Self { noise, voice: Some(voice), level: Some(voice) }
    }
}

/// Everything that is done to one microphone, which has one side or two.
pub struct Chain {
    low: Vec<LowCut>,
    noise: Vec<Denoise>,
    level: Option<Leveler>,
    gain: f32,
}

impl Chain {
    pub fn new(voice: &Voice, profile: &Profile, rate: u32, sides: usize) -> Self {
        let noise = voice.noise > 0.0 && !profile.noise.is_empty();
        let of = |used: bool| 0..if used { sides } else { 0 };
        Self {
            low: of(voice.low_cut).map(|_| LowCut::new(rate)).collect(),
            noise: of(noise).map(|_| Denoise::new(&profile.noise, voice.noise.min(1.0))).collect(),
            level: profile.voice.filter(|_| voice.even).map(|v| Leveler::new(v, rate)),
            gain: if voice.mute { 0.0 } else { 10f32.powf(voice.gain / 20.0) },
        }
    }

    /// Whether a [`Profile`] is of any use for these settings.
    pub fn needs_profile(voice: &Voice) -> bool {
        !voice.mute && (voice.noise > 0.0 || voice.even)
    }

    /// Samples that come out later than they went in.
    pub fn delay(&self) -> usize {
        self.noise.first().map_or(0, |n| n.shape.len() - n.hop)
    }

    /// Samples that have to follow the last one, so that it comes out.
    pub fn rest(&self) -> usize {
        self.noise.first().map_or(0, |n| n.shape.len())
    }

    /// Takes and gives one part for each side.
    pub fn feed(&mut self, mut sound: Vec<Vec<f32>>) -> Vec<Vec<f32>> {
        sound.iter_mut().zip(&mut self.low).for_each(|(s, low)| low.apply(s));
        sound.iter_mut().zip(&mut self.noise).for_each(|(s, noise)| *s = noise.feed(s));
        if let Some(level) = &mut self.level {
            level.apply(&mut sound);
        }
        if self.gain != 1.0 {
            sound.iter_mut().flatten().for_each(|s| *s *= self.gain);
        }
        sound
    }
}

/// Turns music down while someone talks.
pub struct Ducker {
    attack: f32,
    release: f32,
    power: f32,
    threshold: f32,
    gain: f32,
    slow: [f32; 2],
}

impl Ducker {
    /// `voice` is the level of the voices in dBFS.
    pub fn new(voice: f32, rate: u32) -> Self {
        let part = |seconds: f32| 1.0 - (-1.0 / (seconds * rate as f32)).exp();
        Self {
            attack: part(0.01),
            // Bridges the gaps between words.
            release: part(0.25),
            power: 0.0,
            threshold: 10f32.powf((voice - 18.0) / 10.0),
            gain: 1.0,
            slow: [part(0.1), part(0.6)],
        }
    }

    /// What to multiply the music with while `voice` is heard.
    pub fn feed(&mut self, voice: f32) -> f32 {
        const LOW: f32 = 0.2; // -14 dB
        let now = voice * voice;
        self.power += (now - self.power) * if now > self.power { self.attack } else { self.release };
        let to = if self.power > self.threshold { LOW } else { 1.0 };
        self.gain += (to - self.gain) * if to < self.gain { self.slow[0] } else { self.slow[1] };
        self.gain
    }
}

/// Butterworth, 12 dB for each octave.
struct LowCut {
    b: f64,
    a: [f64; 2],
    past: [f64; 2],
}

impl LowCut {
    fn new(rate: u32) -> Self {
        let k = (f64::from(PI) * f64::from(RUMBLE) / f64::from(rate)).tan();
        let norm = 1.0 / (1.0 + std::f64::consts::SQRT_2 * k + k * k);
        Self { b: norm, a: [2.0 * (k * k - 1.0) * norm, (1.0 - std::f64::consts::SQRT_2 * k + k * k) * norm], past: [0.0; 2] }
    }

    fn apply(&mut self, sound: &mut [f32]) {
        for s in sound {
            let x = f64::from(*s);
            let y = self.b * x + self.past[0];
            self.past = [-2.0 * self.b * x - self.a[0] * y + self.past[1], self.b * x - self.a[1] * y];
            *s = y as f32;
        }
    }
}

/// Turns down frequencies while they hold nothing but noise. The estimate of Ephraim and Malah
/// keeps what remains from twittering.
struct Denoise {
    forward: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    shape: Vec<f32>,
    hop: usize,
    noise: Vec<f32>,
    /// The least that remains of noise.
    floor: f32,
    /// Voice against noise in the window before.
    before: Vec<f32>,
    input: VecDeque<f32>,
    sum: Vec<f32>,
    time: Vec<f32>,
    bins: Vec<Complex32>,
}

impl Denoise {
    fn new(noise: &[f32], amount: f32) -> Self {
        let n = (noise.len() - 1) * 2;
        let mut planner = RealFftPlanner::new();
        let (forward, back) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
        let hop = n / 4;
        Self {
            shape: shape(n),
            hop,
            noise: noise.iter().map(|p| p * 1.5 + 1e-12).collect(),
            floor: 10f32.powf(-24.0 * amount / 20.0),
            before: vec![0.0; noise.len()],
            input: vec![0.0; n - hop].into(),
            sum: vec![0.0; n],
            time: forward.make_input_vec(),
            bins: forward.make_output_vec(),
            forward,
            back,
        }
    }

    fn feed(&mut self, sound: &[f32]) -> Vec<f32> {
        let n = self.shape.len();
        let mut out = Vec::with_capacity(sound.len() + self.hop);
        self.input.extend(sound);
        while self.input.len() >= n {
            for ((t, s), h) in self.time.iter_mut().zip(&self.input).zip(&self.shape) {
                *t = s * h;
            }
            self.input.drain(..self.hop);
            let mut fine = self.forward.process(&mut self.time, &mut self.bins).is_ok();
            for ((bin, noise), before) in self.bins.iter_mut().zip(&self.noise).zip(&mut self.before) {
                let now = bin.norm_sqr() / noise;
                let voice = 0.96 * *before + 0.04 * (now - 1.0).max(0.0);
                let gain = (voice / (1.0 + voice)).max(self.floor);
                *before = gain * gain * now;
                *bin *= gain;
            }
            fine &= self.back.process(&mut self.bins, &mut self.time).is_ok();
            if fine {
                // Four windows overlap, which adds up to two.
                let scale = 0.5 / n as f32;
                for ((sum, t), h) in self.sum.iter_mut().zip(&self.time).zip(&self.shape) {
                    *sum += t * h * scale;
                }
            }
            out.extend_from_slice(&self.sum[..self.hop]);
            self.sum.copy_within(self.hop.., 0);
            self.sum[n - self.hop..].fill(0.0);
        }
        out
    }
}

/// Brings a voice to [`TARGET`] and holds back its loud moments, on both sides alike.
struct Leveler {
    gain: f32,
    attack: f32,
    release: f32,
    power: f32,
}

impl Leveler {
    fn new(voice: f32, rate: u32) -> Self {
        let part = |seconds: f32| 1.0 - (-1.0 / (seconds * rate as f32)).exp();
        let gain = (TARGET - voice).clamp(-24.0, 24.0);
        Self { gain: 10f32.powf(gain / 20.0), attack: part(0.008), release: part(0.18), power: 0.0 }
    }

    fn apply(&mut self, sound: &mut [Vec<f32>]) {
        const RATIO: f32 = 3.0;
        const KNEE: f32 = 8.0;
        for i in 0..sound.first().map_or(0, Vec::len) {
            sound.iter_mut().for_each(|side| side[i] *= self.gain);
            let now = sound.iter().map(|side| side[i] * side[i]).sum::<f32>() / sound.len() as f32;
            self.power += (now - self.power) * if now > self.power { self.attack } else { self.release };
            let over = 10.0 * self.power.max(1e-12).log10() - TARGET;
            let over = match over {
                o if o <= -KNEE / 2.0 => continue,
                o if o < KNEE / 2.0 => (o + KNEE / 2.0).powi(2) / (2.0 * KNEE),
                o => o,
            };
            let less = 10f32.powf(-over * (1.0 - 1.0 / RATIO) / 20.0);
            sound.iter_mut().for_each(|side| side[i] *= less);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// White noise that is the same every time.
    fn hiss(n: usize, level: f32) -> Vec<f32> {
        let mut x = 1u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
        };
        (0..n).map(|_| next()).collect()
    }

    /// Two seconds of a buzz like a voice, two seconds of pause, and again.
    fn voice(n: usize, level: f32) -> Vec<f32> {
        let buzz = |t: f32| (1..20).map(|k| (TAU * 140.0 * k as f32 * t).sin() / k as f32).sum::<f32>();
        (0..n).map(|i| i as f32 / RATE as f32).map(|t| if t % 4.0 < 2.0 { buzz(t) * level } else { 0.0 }).collect()
    }

    fn run(voice: &Voice, sound: &[f32]) -> Vec<f32> {
        let windows: Vec<Vec<f32>> = sound.chunks_exact(window(RATE)).map(<[f32]>::to_vec).collect();
        let mut chain = Chain::new(voice, &Profile::new(&windows), RATE, 1);
        let mut out = Vec::new();
        for part in sound.chunks(1000) {
            out.extend(chain.feed(vec![part.to_vec()]).remove(0));
        }
        let rest = chain.rest();
        out.extend(chain.feed(vec![vec![0.0; rest]]).remove(0));
        out[chain.delay()..chain.delay() + sound.len()].to_vec()
    }

    fn db(sound: &[f32]) -> f32 {
        10.0 * (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).log10()
    }

    fn seconds(sound: &[f32], from: f32, to: f32) -> &[f32] {
        &sound[(from * RATE as f32) as usize..(to * RATE as f32) as usize]
    }

    #[test]
    fn noise_goes_and_the_voice_stays() {
        let n = RATE as usize * 8;
        let (clean, noise) = (voice(n, 0.1), hiss(n, 0.01));
        let dirty: Vec<f32> = clean.iter().zip(&noise).map(|(a, b)| a + b).collect();
        let out = run(&Voice { noise: 1.0, ..Voice::default() }, &dirty);
        let less = db(seconds(&dirty, 6.5, 7.5)) - db(seconds(&out, 6.5, 7.5));
        assert!(less > 15.0, "only {less:.1} dB less noise in the pause");
        // Compared with the clean voice, the error must have shrunk: also a proof that nothing is late.
        let error = |s: &[f32]| {
            let e: Vec<f32> = s.iter().zip(&clean).map(|(a, b)| a - b).collect();
            db(seconds(&e, 4.5, 5.8))
        };
        assert!(error(&out) < error(&dirty) - 3.0, "{} against {}", error(&out), error(&dirty));
        // A recording without pauses, or of nothing but noise, is left alone.
        assert_eq!(run(&Voice { noise: 1.0, even: true, ..Voice::default() }, &noise), noise);
    }

    #[test]
    fn voices_become_equally_loud() {
        let level = |by: f32| {
            let n = RATE as usize * 8;
            let sound: Vec<f32> = voice(n, by).iter().zip(hiss(n, by * 0.01)).map(|(a, b)| a + b).collect();
            db(seconds(&run(&Voice { even: true, ..Voice::default() }, &sound), 4.5, 5.8))
        };
        let (quiet, loud) = (level(0.02), level(0.3));
        assert!((quiet - loud).abs() < 0.5, "{quiet} and {loud}");
    }

    #[test]
    fn rumble_goes_and_the_voice_stays() {
        let level = |hz: f32| {
            let tone: Vec<f32> = (0..RATE).map(|i| (TAU * hz * i as f32 / RATE as f32).sin()).collect();
            let out = run(&Voice { low_cut: true, ..Voice::default() }, &tone);
            db(seconds(&out, 0.5, 1.0)) - db(&tone)
        };
        assert!(level(20.0) < -22.0 && level(200.0) > -0.3, "{} and {}", level(20.0), level(200.0));
    }

    /// One side is quieter; it has to stay so by the same amount.
    #[test]
    fn a_stereo_voice_stays_at_its_place() {
        let n = RATE as usize * 8;
        let left: Vec<f32> = voice(n, 0.2).iter().zip(hiss(n, 0.0005)).map(|(a, b)| a + b).collect();
        let right: Vec<f32> = left.iter().map(|s| s * 0.5).collect();
        let windows: Vec<Vec<f32>> =
            [&left, &right].iter().flat_map(|s| s.chunks_exact(window(RATE)).map(<[f32]>::to_vec)).collect();
        let voice = Voice { even: true, low_cut: true, ..Voice::default() };
        let mut chain = Chain::new(&voice, &Profile::new(&windows), RATE, 2);
        let out = chain.feed(vec![left, right]);
        assert!(out[0].iter().zip(&out[1]).all(|(l, r)| (l * 0.5 - r).abs() < 1e-5));
    }

    #[test]
    fn volume_and_mute() {
        let louder = run(&Voice { gain: 6.0206, ..Voice::default() }, &[0.1, -0.2]);
        assert!((louder[0] - 0.2).abs() < 1e-5 && (louder[1] + 0.4).abs() < 1e-5);
        assert_eq!(run(&Voice { mute: true, ..Voice::default() }, &[0.1, -0.2]), [0.0, 0.0]);
    }
}
