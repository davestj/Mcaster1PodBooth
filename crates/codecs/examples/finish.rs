// SPDX-License-Identifier: GPL-3.0-or-later
//! Makes an episode without a window: `finish <out.mp3> <recording.wav>...`
//! PIECES=2.3-4.8,5.4-9 in the environment keeps only those seconds. VOICE=1 cleans every voice up.
//! INTRO=<any sound file> plays before it, with 2 seconds below the voices.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let [out, files @ ..] = args.as_slice() else { return Err("usage: finish <out.mp3> <recording.wav>...".into()) };
    let mut sound = podbooth_codecs::Sound::plain(files);
    if let Ok(kept) = std::env::var("PIECES") {
        let span = |s: &str| s.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        sound.pieces = kept.split(',').filter_map(span).collect();
    }
    if std::env::var_os("VOICE").is_some() {
        sound.files.iter_mut().for_each(|(_, v)| (v.low_cut, v.even, v.noise) = (true, true, 0.7));
    }
    if let Some(file) = std::env::var_os("INTRO") {
        let folder = out.with_extension("sounds");
        let (name, seconds) = podbooth_codecs::import(file.as_ref(), &folder)?;
        sound.intro = Some(podbooth_codecs::Music { path: folder.join(name), gain: 0.0, seconds });
        sound.overlap = 2.0;
    }
    let start = std::time::Instant::now();
    podbooth_codecs::Mix::open(&sound)?;
    println!("opened in {:.3} s", start.elapsed().as_secs_f64());
    println!("{:#?}", podbooth_codecs::finish(&sound, &podbooth_codecs::Tags::default(), out, |_| true)?);
    println!("took {:.2} s", start.elapsed().as_secs_f64());
    Ok(())
}
