// SPDX-License-Identifier: GPL-3.0-or-later
//! Makes a video of two films, changing every five seconds and then both together, with two seconds of a gold cover before and after:
//! `join <sound.wav at 48 kHz> <a.mov> <b.mov> <out.mp4> <seconds>`.

use std::time::Instant;

use podbooth_camera::{HEIGHT, Movie, Picture, Quality, Shot, WIDTH, make};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [sound, a, b, out, seconds] = args.as_slice() else { return Err("which files?".into()) };
    let seconds: f64 = seconds.parse().map_err(|_| "how many seconds?")?;
    let shots = (0..(seconds / 5.0) as usize).map(|i| {
        let at = i as f64 * 5.0;
        let films = [vec![a], vec![b], vec![a, b], vec![a, b, a], vec![a, b, a, b]][i % 5].clone();
        Shot { from: 2.0 + at, to: 7.0 + at, films: films.into_iter().map(|f| (f.into(), at)).collect() }
    });
    let cover = Picture { width: WIDTH, height: HEIGHT, data: [255, 196, 46, 255].repeat(WIDTH * HEIGHT), number: 0 };
    let movie = Movie {
        sound: sound.into(),
        rate: 48_000,
        seconds: seconds + 4.0,
        shots: shots.collect(),
        cover: Some(cover),
        labels: Vec::new(),
        quality: Quality::FULL,
    };
    let begun = Instant::now();
    make(&movie, out.as_ref(), &mut |_| true)?;
    let took = begun.elapsed().as_secs_f64();
    println!("{:.0} s of video in {took:.1} s, {:.1} times as fast", movie.seconds, movie.seconds / took);
    Ok(())
}
