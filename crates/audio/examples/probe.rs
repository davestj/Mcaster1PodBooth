// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests a sound device without a window: `probe <input> <seconds> <file.wav> [<recording> <output>]`.
//! With a recording, it is played on `<output>` meanwhile, which shows that both work.

use std::path::Path;
use std::time::Duration;

use podbooth_audio::{InputSettings, Player, record};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, seconds, file, rest @ ..] = args.as_slice() else {
        for d in podbooth_audio::inputs()? {
            println!("{d:?}");
        }
        return Ok(());
    };
    let player = match rest {
        [sound, output] => Some(Player::start(&podbooth_codecs::Sound::plain(&[sound.into()]), 0.0, Some(output))?),
        _ => None,
    };
    let settings = InputSettings { device: Some(input.clone()), ..Default::default() };
    let take = record(settings, Duration::from_secs_f64(seconds.parse()?), Path::new(file))?;
    println!("{take:#?}");
    if let Some(player) = player {
        println!("played to {:.2} s, highest level {:.3}", player.position(), player.peak());
    }
    Ok(())
}
