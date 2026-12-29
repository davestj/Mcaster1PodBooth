// SPDX-License-Identifier: GPL-3.0-or-later
//! Hears the first input of a device on an output: `hear <input> <output> <dB> <seconds> [quick] [<file.wav>]`.
//! With a file, what the input hears is also recorded.

use std::time::Duration;

use podbooth_audio::{Event, Input, InputSettings, Part};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, gain, seconds, rest @ ..] = args.as_slice() else {
        return Err("usage: hear <input> <output> <dB> <seconds> [quick] [<file.wav>]".into());
    };
    let quick = rest.first().is_some_and(|r| r == "quick");
    let input = Input::open(InputSettings { device: Some(input.clone()), quick, ..Default::default() });
    let Event::Ready(format) = input.wait(Duration::from_secs(10))? else { return Err("the input didn't open".into()) };
    input.hear([1, 1]);
    let monitor = input.monitor(&format, gain.parse()?, Some(output))?;
    if let Some(file) = rest.iter().find(|r| r.ends_with(".wav")) {
        input.start(vec![Part { path: file.into(), channels: vec![0] }], None);
    }
    let seconds: f64 = seconds.parse()?;
    for _ in 0..(seconds * 10.0) as u32 {
        std::thread::sleep(Duration::from_millis(100));
        if monitor.howled() {
            println!("switched itself off: the output feeds the input");
            break;
        }
    }
    println!("delay as told by the devices {:.1} ms, {} gaps", monitor.delay() * 1000.0, monitor.gaps());
    input.stop();
    if rest.iter().any(|r| r.ends_with(".wav")) {
        input.wait(Duration::from_secs(5))?;
    }
    Ok(())
}
