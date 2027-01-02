// SPDX-License-Identifier: GPL-3.0-or-later
//! Sound devices: finding them, recording and playing.
#![forbid(unsafe_code)]

mod monitor;
mod play;
mod record;

pub use monitor::{Ear, Monitor, Mouth, Whisper};
pub(crate) use play::put;
pub use play::{Player, Shot};
pub use record::{Event, Input, InputFormat, InputSettings, Part, Take, record};

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    /// Stays the same after a restart.
    pub id: String,
    pub name: String,
    pub channels: u16,
    pub rate: u32,
    pub default: bool,
}

/// How many channels to open a device with: all it has. The converting devices of Linux, "default"
/// among them, take any number up to 64 or more; those get the number they are normally used with.
pub(crate) fn channels_of(counts: impl Iterator<Item = u16>, normal: u16) -> u16 {
    let counts: std::collections::BTreeSet<u16> = counts.collect();
    if counts.len() >= 32 && counts.contains(&normal) { normal } else { counts.last().copied().unwrap_or(0) }
}

pub(crate) fn normal_channels(device: &cpal::Device) -> u16 {
    device.default_input_config().map_or(2, |c| c.channels())
}

/// If the system's sound service has locked up, any call blocks forever, so the first contact is
/// made on a thread that can be abandoned.
pub(crate) fn check_responding() -> Result<()> {
    let (tx, rx) = channel();
    std::thread::spawn(move || tx.send(cpal::default_host().devices().map(|d| d.count())));
    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(r) => r.map(|_| ()).context("listing sound devices"),
        Err(_) => anyhow::bail!("the system's sound service is not responding"),
    }
}

/// Every device with an input, the system's choice first.
pub fn inputs() -> Result<Vec<Device>> {
    check_responding()?;
    let host = cpal::default_host();
    let id = |d: &cpal::Device| d.id().ok().map(|i| i.to_string());
    let default = host.default_input_device().as_ref().and_then(id);
    let mut found: Vec<Device> = host
        .input_devices()?
        .filter_map(|d| {
            let config = d.default_input_config().ok()?;
            let counts = d.supported_input_configs().ok()?.map(|c| c.channels());
            let id = id(&d)?;
            Some(Device {
                name: d.description().ok()?.name().to_owned(),
                channels: channels_of(counts, config.channels()),
                rate: config.sample_rate(),
                default: default.as_ref() == Some(&id),
                id,
            })
        })
        .collect();
    found.sort_by_key(|d| (!d.default, d.name.to_lowercase()));
    Ok(found)
}

/// Somewhere to listen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Stays the same after a restart.
    pub id: String,
    pub name: String,
}

/// Every device that plays sound, the system's choice first. Doesn't open any, as one may be in use.
pub fn outputs() -> Result<Vec<Output>> {
    check_responding()?;
    let host = cpal::default_host();
    let id = |d: &cpal::Device| d.id().ok().map(|i| i.to_string());
    let default = host.default_output_device().as_ref().and_then(id);
    let playing = host.devices()?.filter(DeviceTrait::supports_output);
    let mut found: Vec<Output> =
        playing.filter_map(|d| Some(Output { id: id(&d)?, name: d.description().ok()?.name().to_owned() })).collect();
    found.sort_by_key(|d| (default.as_ref() != Some(&d.id), d.name.to_lowercase()));
    Ok(found)
}

/// Sends the list at first and whenever it changed, until the receiver is dropped.
pub fn watch_inputs() -> Receiver<Result<Vec<Device>>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            let sent = match inputs() {
                Ok(now) if last.as_ref() == Some(&now) => Ok(()),
                Ok(now) => {
                    last = Some(now.clone());
                    tx.send(Ok(now))
                }
                Err(e) => tx.send(Err(e)),
            };
            if sent.is_err() {
                return;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    rx
}

/// Nanoseconds on a clock that every stream shares.
pub(crate) fn clock_nanos() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

/// The moment that belongs to it.
pub(crate) fn instant(nanos: i64) -> Option<Instant> {
    let (now, instant) = (clock_nanos(), Instant::now());
    if nanos <= now {
        instant.checked_sub(Duration::from_nanos((now - nanos) as u64))
    } else {
        instant.checked_add(Duration::from_nanos((nanos - now) as u64))
    }
}

/// Find a device by exact id, or by a part of its name; `None` is the default.
pub(crate) fn find(query: Option<&str>, input: bool) -> Result<cpal::Device> {
    let host = cpal::default_host();
    let Some(query) = query else {
        let device = if input { host.default_input_device() } else { host.default_output_device() };
        return device.with_context(|| format!("there is no sound {}", if input { "input" } else { "output" }));
    };
    let part = query.to_lowercase();
    let mut named = None;
    for d in host.devices()?.filter(|d| if input { d.supports_input() } else { d.supports_output() }) {
        if d.id().is_ok_and(|id| id.to_string() == query) {
            return Ok(d);
        }
        if named.is_none() && d.description().is_ok_and(|n| n.name().to_lowercase().contains(&part)) {
            named = Some(d);
        }
    }
    named.with_context(|| {
        // An id means nothing to people.
        let name = if query.contains(':') { "you chose".to_owned() } else { format!("\"{query}\"") };
        format!("the sound device {name} isn't connected. Choose another one in Preferences, Sound")
    })
}

/// A VU meter's movement: it averages the sound and takes 300 ms to reach a steady level.
pub(crate) struct Meter {
    average: f32,
    peak: f32,
    step: f32,
}

impl Meter {
    pub fn new(rate: u32) -> Self {
        Self { average: 0.0, peak: 0.0, step: 1.0 - 0.01f32.powf(1.0 / (0.3 * rate as f32)) }
    }

    pub fn feed(&mut self, sample: f32) {
        let level = sample.abs();
        self.average += (level - self.average) * self.step;
        self.peak = self.peak.max(level);
    }

    /// Scaled so that a steady tone reads its own peak level.
    pub fn vu(&self) -> f32 {
        self.average * std::f32::consts::FRAC_PI_2
    }

    pub fn take_peak(&mut self) -> f32 {
        std::mem::take(&mut self.peak)
    }
}
