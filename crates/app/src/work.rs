// SPDX-License-Identifier: GPL-3.0-or-later
//! Work that takes a while, each on a thread of its own.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use anyhow::Context;
use podbooth_camera::{HEIGHT, Label, Movie, Quality, Shot, WIDTH};
use podbooth_codecs::{Chapter, Finished, Sound, Tags, after_cuts};
use podbooth_core::{Caption, Clip, Episode, Format, Published, PublishedVideo, SOUNDS, Scene, Show, Take, captions};
use podbooth_publish::{FEED, Failure, Secret, Server, Trust, Upload, check_public, feed, greet, upload};

use crate::cover::Cover;
use crate::label::Pen;

pub struct Job<T> {
    result: Receiver<T>,
    part: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    lost: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    fn start(work: impl FnOnce(&mut dyn FnMut(f32) -> bool) -> T + Send + 'static) -> Self {
        let (tx, result) = channel();
        let (part, stop) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
        let (p, s) = (part.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut progress = |part: f32| {
                p.store(part.to_bits(), Relaxed);
                !s.load(Relaxed)
            };
            let _ = tx.send(work(&mut progress));
        });
        Self { result, part, stop, lost: Arc::default() }
    }

    pub fn part(&self) -> f32 {
        f32::from_bits(self.part.load(Relaxed))
    }

    /// The connection broke, and we try again.
    pub fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }

    pub fn cancel(&self) {
        self.stop.store(true, Relaxed);
    }

    /// `None` while it runs.
    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.result.try_recv() {
            Ok(done) => Some(Ok(done)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the work ended unexpectedly".to_owned())),
        }
    }
}

pub fn check_updates() -> Job<anyhow::Result<crate::updates::Release>> {
    Job::start(|_| crate::updates::ask())
}

pub fn models(address: String) -> Job<anyhow::Result<Vec<String>>> {
    Job::start(move |_| podbooth_ai::models(&address))
}

pub fn load_model(address: String, model: String) -> Job<anyhow::Result<String>> {
    Job::start(move |_| podbooth_ai::load(&address, &model))
}

pub fn ask_model(address: String, model: String, lines: Vec<podbooth_ai::Line>) -> Job<anyhow::Result<String>> {
    Job::start(move |_| podbooth_ai::ask(&address, &model, &lines))
}

pub fn outputs() -> Job<anyhow::Result<Vec<podbooth_audio::Output>>> {
    Job::start(|_| podbooth_audio::outputs())
}

/// Opens a folder in the file manager of the system.
pub fn reveal(folder: &std::path::Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(folder).context("the folder isn't there")?;
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program).arg(folder).spawn().context("the folder can't be opened")?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// `count` is the number of bars for each track.
pub fn outlines(files: Vec<PathBuf>, count: usize) -> Job<Vec<Vec<f32>>> {
    Job::start(move |_| files.iter().map(|f| podbooth_codecs::outline(f, count).unwrap_or_default()).collect())
}

/// A recording of another PodBooth, so that it fits to ours.
pub fn line_up(from: PathBuf, theirs: (f64, f64), to: PathBuf, ours: podbooth_codecs::Place) -> Job<anyhow::Result<()>> {
    Job::start(move |progress| podbooth_codecs::fit(&from, theirs, &to, ours, progress))
}

pub fn finish(show: Show, episode: Episode, take: Take) -> Job<anyhow::Result<Finished>> {
    Job::start(move |progress| {
        let sound = Sound::new(&show, &episode, &take);
        let cover = &show.info.cover;
        let tags = Tags {
            title: episode.info.title.clone(),
            author: show.info.author.clone(),
            show: show.info.title.clone(),
            number: episode.info.number,
            year: jiff::ZonedDateTime::now().year(),
            notes: episode.info.public_notes(),
            cover: if cover.is_empty() { Vec::new() } else { crate::cover::embedded(&show.folder, cover)? },
            chapters: chapters(&take, &sound),
        };
        podbooth_codecs::finish(&sound, &tags, &episode.export(), progress)
    })
}

/// Makes the video, with the same sound as the MP3.
pub fn film(show: Show, episode: Episode, take: Take, format: Format) -> Job<anyhow::Result<Finished>> {
    Job::start(move |progress| {
        let sound = Sound::new(&show, &episode, &take);
        // The system looks at the end of the name to tell what it is.
        let (out, master) = (episode.movie(format), episode.movie(format).with_extension("new.wav"));
        let (mastered, rate) = podbooth_codecs::master(&sound, &master, |p| progress(p * 0.4))?;
        let shots = shots(&take, &sound);
        let films = |films: &[usize]| films.iter().map(|i| &take.films[*i]).collect::<Vec<_>>();
        let labels = labels(&show, &take, &sound);
        let shots = shots.into_iter().map(|(from, scene)| {
            let films = films(&scene.films).into_iter().map(|f| (episode.folder.join(&f.file), scene.from - f.at));
            Shot { from, to: from + scene.to - scene.from, films: films.collect() }
        });
        let cover = &show.info.cover;
        let cover = if cover.is_empty() { None } else { Some(crate::cover::screen(&show.folder, cover, WIDTH, HEIGHT)?) };
        let quality = match format {
            Format::Full => Quality::FULL,
            Format::Web => Quality::WEB,
        };
        let (sound, seconds) = (master.clone(), mastered.seconds);
        let movie = Movie { sound, rate, seconds, shots: shots.collect(), cover, labels, quality };
        let new = out.with_extension("mp4.new");
        let made = podbooth_camera::make(&movie, &new, &mut |p| progress(0.4 + p * 0.6));
        let _ = std::fs::remove_file(&master);
        made.map_err(anyhow::Error::msg)?;
        std::fs::rename(&new, &out).with_context(|| format!("saving {}", out.display()))?;
        let bytes = std::fs::metadata(&out)?.len();
        Ok(Finished { path: out, bytes, ..mastered })
    })
}

/// What viewers see, and where in the video it begins.
fn shots(take: &Take, sound: &Sound) -> Vec<(f64, Scene)> {
    let place = |s: f64| sound.lead() + after_cuts(&sound.pieces, s);
    take.scenes().into_iter().map(|s| (place(s.from), s)).collect()
}

/// When whose name is in the video.
pub fn names(show: &Show, take: &Take, sound: &Sound) -> Vec<Caption> {
    if show.info.nameless {
        return Vec::new();
    }
    let who = |s: &Scene| s.films.iter().map(|i| take.films[*i].name.clone()).collect();
    let seen: Vec<_> = shots(take, sound).iter().map(|(from, s)| (*from, from + s.to - s.from, who(s))).collect();
    captions(&seen)
}

/// The names as pictures, at the lower left of whom they belong to.
fn labels(show: &Show, take: &Take, sound: &Sound) -> Vec<Label> {
    let pen = Pen::new();
    let label = |c: Caption| {
        let (place, count) = c.place;
        let [x, y, w, h] = *podbooth_camera::cells(count).get(place)?;
        // Away from the edge, where players put their buttons.
        let edge = if count == 1 { 96 } else { 40 };
        let (title, line) = show.info.person(&c.name);
        let picture = pen.label(&title, &line, w - edge * 2);
        let y = y + (h - edge).saturating_sub(picture.height);
        Some(Label { from: c.from, to: c.to, x: x + edge, y: y / 2 * 2, picture })
    };
    names(show, take, sound).into_iter().filter_map(label).collect()
}

/// The markers that have names, where they are after cutting and with the intro.
fn chapters(take: &Take, sound: &Sound) -> Vec<Chapter> {
    let end = sound.seconds();
    let mut all: Vec<Chapter> = Vec::new();
    for marker in take.markers.iter().filter(|m| !m.name.trim().is_empty()) {
        let from = sound.lead() + after_cuts(&sound.pieces, marker.at);
        if let Some(last) = all.last_mut() {
            last.to = from;
        }
        // Two that a cut brought to the same place: the later one is about what follows.
        all.retain(|c| c.to > c.from);
        if from < end {
            all.push(Chapter { from, to: end, name: marker.name.trim().to_owned() });
        }
    }
    all
}

/// Copies sounds into a show. Comes back with its folder, as another may be open by then.
pub fn import(files: Vec<PathBuf>, show: PathBuf) -> Job<(PathBuf, Vec<anyhow::Result<Clip>>)> {
    Job::start(move |progress| {
        let one = |(i, from): (usize, &PathBuf)| {
            progress(i as f32 / files.len() as f32);
            let (file, seconds) = podbooth_codecs::import(from, &show.join(SOUNDS))?;
            let name = from.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            Ok(Clip { name, file, gain: 0.0, seconds })
        };
        let clips = files.iter().enumerate().map(one).collect();
        (show, clips)
    })
}

pub fn new_cover(from: PathBuf, folder: PathBuf) -> Job<anyhow::Result<Cover>> {
    Job::start(move |_| crate::cover::prepare(&from, &folder))
}

pub fn cover(folder: PathBuf, file: String) -> Job<anyhow::Result<Cover>> {
    Job::start(move |_| crate::cover::load(&folder, &file))
}

/// What came of talking to the server.
pub enum Sent {
    /// It lets us in. Nothing was sent yet.
    Welcome,
    /// The server confirmed everything. The addresses are what listeners can get, or the text says why not.
    Done(Published, Result<Vec<String>, String>),
    Unknown {
        fingerprint: String,
    },
    Failed(String),
}

pub struct Shipment {
    pub show: Show,
    pub episode: Episode,
    pub seconds: f64,
    /// With the video for the web, which has to be there.
    pub video: bool,
    pub server: Server,
    pub secret: Secret,
    pub trust: Trust,
}

fn answer(result: Result<Sent, Failure>) -> Sent {
    match result {
        Ok(sent) => sent,
        Err(Failure::UnknownHost { fingerprint }) => Sent::Unknown { fingerprint },
        Err(Failure::Other(e)) => Sent::Failed(format!("{e:#}")),
    }
}

/// Whether the server lets us in, before anything takes long.
pub fn knock(server: Server, secret: Secret, trust: Trust) -> Job<Sent> {
    Job::start(move |_| answer(greet(&server, &secret, &trust).map(|()| Sent::Welcome)))
}

pub fn publish(work: Shipment) -> Job<Sent> {
    let lost = Arc::new(AtomicBool::new(false));
    let tell = lost.clone();
    let job = Job::start(move |progress| {
        answer(ship(work, &mut |part, lost| {
            tell.store(lost, Relaxed);
            progress(part)
        }))
    });
    Job { lost, ..job }
}

fn ship(work: Shipment, progress: &mut dyn FnMut(f32, bool) -> bool) -> Result<Sent, Failure> {
    let Shipment { show, mut episode, seconds, video, server, secret, trust } = work;
    let sound = episode.export();
    let name = sound.file_name().and_then(|n| n.to_str()).context("the episode has no file name")?.to_owned();
    let bytes = std::fs::metadata(&sound).context("the MP3 isn't there")?.len();
    // Publishing again replaces the file, but the episode keeps its date.
    let date = episode.info.published.as_ref().map_or_else(jiff::ZonedDateTime::now, |p| p.date.clone());
    // On the server it needs no second ending.
    let film = episode.movie(Format::Web);
    let video = if video {
        let bytes = std::fs::metadata(&film).context("the video isn't there")?.len();
        let file = episode.movie(Format::Full).file_name().and_then(|n| n.to_str()).context("the video has no name")?.to_owned();
        Some(PublishedVideo { file, bytes })
    } else {
        None
    };
    let done = Published { date, file: name.clone(), bytes, seconds: seconds.round() as u64, video: video.clone() };
    episode.info.published = Some(done.clone());

    let (mut all, problems) = show.episodes();
    if let Some(problem) = problems.first() {
        // Its episode would vanish from the feed, and from the apps of listeners.
        return Err(anyhow::anyhow!("nothing was sent, because {problem}").into());
    }
    all.iter_mut().filter(|e| e.folder == episode.folder).for_each(|e| *e = episode.clone());
    let xml = show.folder.join(FEED);
    std::fs::write(&xml, feed(&show.info, &all, &server)).context("writing the feed")?;

    // The feed goes last, so it never names a file that isn't there yet.
    let mut files = vec![Upload { path: sound, name: name.clone(), mime: "audio/mpeg" }];
    if let Some(video) = &video {
        files.push(Upload { path: film, name: video.file.clone(), mime: "video/mp4" });
    }
    if !show.info.cover.is_empty() {
        files.push(Upload { path: show.folder.join(&show.info.cover), name: show.info.cover.clone(), mime: "image/jpeg" });
    }
    files.push(Upload { path: xml, name: FEED.to_owned(), mime: "application/rss+xml" });
    upload(&server, &secret, &trust, &files, progress)?;
    let all = std::iter::once((&name, bytes)).chain(video.as_ref().map(|v| (&v.file, v.bytes)));
    let public = all.map(|(name, bytes)| {
        let url = server.public(name);
        check_public(&url, bytes, server.authority.as_deref()).map(|()| url).map_err(|e| format!("{e:#}"))
    });
    let public = public.collect();
    Ok(Sent::Done(done, public))
}

#[cfg(test)]
mod tests {
    use super::*;
    use podbooth_core::Marker;

    #[test]
    fn chapters_move_with_the_cuts() {
        let marker = |at, name: &str| Marker { at, name: name.into() };
        let markers = vec![marker(0.0, "A"), marker(2.0, ""), marker(4.0, "Cut"), marker(4.5, "B"), marker(9.0, "Gone")];
        let mut take = Take::default();
        (take.rate, take.frames, take.markers) = (1000, 10_000, markers);
        assert!(take.cut((3.0, 5.0)) && take.cut((8.0, 10.0)));
        let chapter = |from, to, name: &str| Chapter { from, to, name: name.into() };
        let sound = Sound { pieces: take.pieces(), ..Sound::plain(&[]) };
        assert_eq!(chapters(&take, &sound), [chapter(0.0, 3.0, "A"), chapter(3.0, 6.0, "B")]);
    }
}
