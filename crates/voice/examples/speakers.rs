// SPDX-License-Identifier: GPL-3.0-or-later
//! How much of our voice comes back from somebody who listens on loudspeakers: `speakers <device> <voice.f32>`, a voice of at least 12
//! seconds, 48 kHz, mono, as plain 32 bit floats. The device gives back what is played on it, as "Loopback Audio" does.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use podbooth_audio::{Ear, Event, Input, InputSettings};
use podbooth_net::{Net, Role};
use podbooth_voice::{FRAME, Live, Orders, RATE, Room};

fn until(what: &str, mut look: impl FnMut() -> bool) -> Result<()> {
    let start = Instant::now();
    while !look() {
        ensure!(start.elapsed() < Duration::from_secs(10), "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    let device = words.next().context("a device is needed")?;
    let bytes = std::fs::read(words.next().context("a voice is needed")?)?;
    let voice: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    ensure!(voice.len() >= 12 * RATE as usize, "the voice is too short");
    let folder = std::env::temp_dir().join(format!("podbooth-speakers-{}", std::process::id()));
    let open = |name: &str, role| {
        let mut net = Net::new(&folder.join(name), true);
        net.set(|c| (c.on, c.name, c.role, c.voice) = (true, name.to_owned(), role, true));
        net
    };
    let (host, alex) = (open("host", Role::Hostmaster), open("alex", Role::Cohost));
    host.connect_to(&format!("127.0.0.1:{}", alex.port().context("no port")?))?;
    until("both ask", || host.pairing().is_some() && alex.pairing().is_some())?;
    host.answer(true);
    alex.answer(true);
    let (ours, theirs) = (host.voices().context("no way")?, alex.voices().context("no way")?);
    until("the voices are on", || !ours.people().is_empty() && !theirs.people().is_empty())?;

    let input = Input::open(InputSettings { device: Some(device.clone()), ..Default::default() });
    let Event::Ready(format) = input.wait(Duration::from_secs(20))? else { bail!("the device can't record") };
    let live = Live::start(theirs);
    input.speak(1);
    live.set_mouth(Some(input.mouth(&format, RATE)));
    let ear = Ear::open(RATE, 0.0, Some(&device))?;
    live.set_ear(Some(ear.whisper()));
    let mut room = Room::default();
    for remove in [false, true] {
        live.remove_echo(remove);
        let (begun, mut second, mut levels) = (Instant::now(), 0.0f64, Vec::new());
        for (tick, said) in (1u32..).zip(voice.as_chunks::<FRAME>().0.iter().take(1200)) {
            let back = room.tick(&ours, &Orders::default(), said);
            second += back.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
            if tick % 200 == 0 {
                levels.push(format!("{:.1}", 10.0 * (second / f64::from(2 * RATE)).max(1e-12).log10()));
                second = 0.0;
            }
            std::thread::sleep((begun + Duration::from_millis(10) * tick).saturating_duration_since(Instant::now()));
        }
        println!("echo removed: {remove}. What comes back, in dB, every 2 seconds: {}", levels.join(" "));
    }
    drop((live, host, alex));
    std::fs::remove_dir_all(folder)?;
    Ok(())
}
