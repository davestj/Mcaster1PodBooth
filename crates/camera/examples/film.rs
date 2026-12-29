// SPDX-License-Identifier: GPL-3.0-or-later
//! Records with every camera at once: `film <folder> <seconds> <number of one camera, or all> <takes>`. Without a folder it only lists them.

use std::time::{Duration, Instant};

use podbooth_camera::{Camera, cameras};

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let found = cameras();
    for (i, camera) in found.iter().enumerate() {
        println!("{i}: {}", camera.name);
    }
    let Some(folder) = args.next() else { return Ok(()) };
    let seconds: f64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let only: Option<usize> = args.next().and_then(|s| s.parse().ok());
    let takes: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut open = Vec::new();
    for (i, device) in found.iter().enumerate().filter(|(i, _)| only.is_none_or(|o| o == *i)) {
        match Camera::open(&device.id) {
            Ok(camera) => open.push((i, camera)),
            Err(e) => println!("{i}: {e}"),
        }
    }
    // An iPhone needs a moment until it sends.
    let begun = Instant::now();
    while open.iter().any(|(_, c)| c.after(0).is_none()) && begun.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(20));
    }
    for take in 1..=takes {
        let start = Instant::now();
        for (i, camera) in &open {
            println!("{i}: {:?}, first picture seen after {:.1} s", camera.size(), begun.elapsed().as_secs_f64());
            camera.record(&std::path::Path::new(&folder).join(format!("camera-{i}-{take}.mov")))?;
        }
        std::thread::sleep(Duration::from_secs_f64(seconds));
        open.iter().for_each(|(_, c)| c.stop());
        for (i, camera) in &open {
            let done = loop {
                if let Some(done) = camera.finished() {
                    break done;
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            match done {
                Ok(clip) => {
                    // Before the order, if the picture was on its way already.
                    let ms = |a: Instant, b: Instant| a.saturating_duration_since(b).as_secs_f64() * 1000.0;
                    let after = ms(clip.started, start) - ms(start, clip.started);
                    println!(
                        "{i}: {} pictures in {:.3} s, {} lost, begun {after:.1} ms after the order",
                        clip.frames, clip.seconds, clip.lost
                    );
                }
                Err(e) => println!("{i}: {e}"),
            }
            if let Some(problem) = camera.problem() {
                println!("{i}: {problem}");
            }
        }
    }
    Ok(())
}
