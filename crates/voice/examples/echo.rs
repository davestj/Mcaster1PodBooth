// SPDX-License-Identifier: GPL-3.0-or-later
//! How long a voice takes from one person to the other, and whether it has gaps: `echo <device> <seconds> <file.wav>`.
//! The device has to give back what is played on it, as "Loopback Audio" does. We play clicks on it. The hostmaster hears them with
//! its microphone, and the co-host plays them on the same device again, quieter. The recording has both, one delay apart.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use podbooth_audio::{Ear, Event, Input, InputSettings, Part};
use podbooth_net::{Net, Role};
use podbooth_voice::{FRAME, Live, RATE, SILENCE};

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
    let seconds: u32 = words.next().context("for how many seconds?")?.parse()?;
    let file = PathBuf::from(words.next().context("a file is needed")?);
    let folder = std::env::temp_dir().join(format!("podbooth-echo-{}", std::process::id()));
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
    let (talks, listens) = (Live::start(ours), Live::start(theirs));
    input.speak(1);
    talks.set_mouth(Some(input.mouth(&format, RATE)));
    let ear = Ear::open(RATE, -12.0, Some(&device))?;
    listens.set_ear(Some(ear.whisper()));
    let clicks = Ear::open(RATE, 0.0, Some(&device))?;
    let whisper = clicks.whisper();
    std::thread::sleep(Duration::from_secs(1));
    let (begun, gaps) = (Instant::now(), ear.gaps());
    input.start(vec![Part { path: file, channels: vec![0] }], None);
    let mut most = 0.0f64;
    for tick in 0..seconds * 100 {
        let mut sound = SILENCE;
        if tick % 100 == 50 {
            // Short, and easy to find again.
            for (i, s) in sound.iter_mut().enumerate().take(FRAME / 4) {
                *s = (i as f32 * 0.4).sin() * 0.8;
            }
        }
        whisper.say(&sound);
        if let Some(heard) = listens.heard().values().next() {
            most = most.max(heard.delay);
        }
        std::thread::sleep((begun + Duration::from_millis(10) * (tick + 1)).saturating_duration_since(Instant::now()));
    }
    input.stop();
    let Event::Finished(takes) = input.wait(Duration::from_secs(10))? else { bail!("no recording") };
    for (who, voice) in listens.heard().values().map(|v| ("co-host", v)).chain(talks.heard().values().map(|v| ("hostmaster", v)))
    {
        println!("{who}: lost {:.2} %, waits {:.0} ms", voice.lost * 100.0, voice.delay * 1000.0);
    }
    println!(
        "{:.1} s at {} Hz, gaps in the ear {}, longest wait {:.0} ms",
        takes[0].seconds(),
        format.rate,
        ear.gaps() - gaps,
        most * 1000.0
    );
    drop((talks, listens, host, alex));
    std::fs::remove_dir_all(folder)?;
    Ok(())
}
