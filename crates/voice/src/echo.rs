// SPDX-License-Identifier: GPL-3.0-or-later
//! Takes out of our microphone what comes from our loudspeakers, so that the others don't hear themselves come back. Recordings don't
//! pass through here.

use anyhow::{Result, anyhow};
use sonora::{AudioProcessing, Config, StreamConfig, config::EchoCanceller};

use crate::stream::{Piece, RATE, SILENCE};

/// Learns the room while the others talk, which takes it about a second.
pub struct Echo(Box<AudioProcessing>);

impl Default for Echo {
    fn default() -> Self {
        let mono = StreamConfig::new(RATE, 1);
        let config = Config { echo_canceller: Some(EchoCanceller::default()), ..Config::default() };
        Self(Box::new(AudioProcessing::builder().config(config).capture_config(mono).render_config(mono).build()))
    }
}

impl Echo {
    /// What goes to the loudspeakers, every 10 ms, also when it is silence.
    pub fn plays(&mut self, sound: &Piece) -> Result<()> {
        let mut same = SILENCE;
        self.0.process_render_f32(&[sound], &mut [&mut same]).map_err(|e| anyhow!("{e:?}"))
    }

    /// The microphone without it.
    pub fn clean(&mut self, mic: &Piece) -> Result<Piece> {
        let mut out = SILENCE;
        self.0.process_capture_f32(&[mic], &mut [&mut out]).map_err(|e| anyhow!("{e:?}"))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::stream::FRAME;

    /// Something like syllables: noise that comes and goes.
    fn babble(seconds: usize, mut seed: u32, pace: f64) -> Vec<f32> {
        let mut low = 0.0f32;
        (0..seconds * RATE as usize)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                low += (seed as f32 / u32::MAX as f32 - 0.5 - low) * 0.2;
                let open = (i as f64 / f64::from(RATE) * pace * std::f64::consts::TAU).sin().max(0.0) as f32;
                low * open * 1.5
            })
            .collect()
    }

    fn rms(sound: &[f32]) -> f32 {
        (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).sqrt()
    }

    fn run(far: &[f32], mic: &[f32]) -> Vec<f32> {
        let mut echo = Echo::default();
        let mut out = Vec::new();
        for (far, mic) in far.as_chunks::<FRAME>().0.iter().zip(mic.as_chunks::<FRAME>().0) {
            echo.plays(far).unwrap();
            out.extend(echo.clean(mic).unwrap());
        }
        out
    }

    #[test]
    fn the_others_do_not_come_back_and_we_stay() {
        let second = RATE as usize;
        let (far, near) = (babble(8, 7, 2.3), babble(8, 99, 3.1));
        // The room: 60 ms until it is back, and a reflection.
        let back = |i: usize, late: usize| i.checked_sub(late * 48).map_or(0.0, |k| far[k]);
        let echo: Vec<f32> = (0..far.len()).map(|i| back(i, 60) * 0.4 + back(i, 73) * 0.15).collect();
        let end = 5 * second..8 * second;
        let less = 20.0 * (rms(&run(&far, &echo)[end.clone()]) / rms(&echo[end.clone()])).log10();
        assert!(less < -25.0, "the echo is only {less:.1} dB quieter");
        let alone = run(&vec![0.0; near.len()], &near);
        let change = 20.0 * (rms(&alone[end.clone()]) / rms(&near[end])).log10();
        assert!(change.abs() < 2.0, "our own voice changes by {change:.1} dB");
    }
}
