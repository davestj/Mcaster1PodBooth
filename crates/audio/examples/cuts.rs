// SPDX-License-Identifier: GPL-3.0-or-later
//! Plays seconds 2.3 to 4.8 and 5.4 to 9 of a recording and tells where it is: `cuts <recording.wav> <output>`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, output] = args.as_slice() else { return Err("usage: cuts <recording.wav> <output>".into()) };
    let sound = podbooth_codecs::Sound { pieces: vec![(2.3, 4.8), (5.4, 9.0)], ..podbooth_codecs::Sound::plain(&[file.into()]) };
    let start = std::time::Instant::now();
    let player = podbooth_audio::Player::start(&sound, 0.0, Some(output))?;
    while !player.ended() {
        println!("{:.1} s: at {:.2}", start.elapsed().as_secs_f64(), player.position());
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    println!("ended after {:.1} s at {:.2}", start.elapsed().as_secs_f64(), player.position());
    Ok(())
}
