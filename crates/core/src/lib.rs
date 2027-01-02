// SPDX-License-Identifier: GPL-3.0-or-later
//! Shows and episodes. Each is a folder with a readable file in it, so everything can be copied
//! and backed up without this program.
#![forbid(unsafe_code)]

mod angles;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use jiff::ZonedDateTime;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub use angles::{Angle, Caption, EVERYONE, Scene, captions};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowInfo {
    pub title: String,
    pub author: String,
    pub description: String,
    /// As in `en-us`.
    pub language: String,
    /// For directories only. Not shown to listeners by most of them, but public.
    pub email: String,
    pub website: String,
    pub explicit: bool,
    /// Name of the picture in the folder of the show.
    pub cover: String,
    pub music: Music,
    /// For the soundboard, and to choose the music from.
    pub sounds: Vec<Clip>,
    /// Publishing sends no video, even if there are cameras.
    pub audio_only: bool,
    /// No names in the videos.
    pub nameless: bool,
    pub people: Vec<Person>,
}

impl ShowInfo {
    /// The two lines that viewers read about someone, by the name in the recordings.
    pub fn person(&self, name: &str) -> (String, String) {
        let person = self.people.iter().find(|p| p.name == name);
        let title = person.map(|p| p.title.trim()).filter(|t| !t.is_empty()).unwrap_or(name);
        (title.to_owned(), person.map(|p| p.line.trim().to_owned()).unwrap_or_default())
    }

    pub fn person_mut(&mut self, name: &str) -> &mut Person {
        let at = self.people.iter().position(|p| p.name == name).unwrap_or_else(|| {
            self.people.push(Person { name: name.to_owned(), ..Person::default() });
            self.people.len() - 1
        });
        &mut self.people[at]
    }
}

/// How someone is introduced in videos.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    /// As their camera is named.
    pub name: String,
    /// What viewers read instead, if anything.
    pub title: String,
    /// Below it, like "Host of the show".
    pub line: String,
}

/// A part of the show in its rundown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Segment {
    pub title: String,
    /// As planned.
    pub seconds: f64,
    /// Number of the person who is on. `None`: everyone.
    pub who: Option<u32>,
}

impl Default for Segment {
    fn default() -> Self {
        Self { title: String::new(), seconds: 300.0, who: None }
    }
}

/// Which of the sounds every episode begins and ends with, by file. Empty: none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Music {
    pub intro: String,
    pub outro: String,
    pub background: String,
    /// Seconds of the intro and outro that people talk over.
    pub overlap: f64,
}

impl Default for Music {
    fn default() -> Self {
        Self { intro: String::new(), outro: String::new(), background: String::new(), overlap: 4.0 }
    }
}

/// Music or a jingle.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    pub name: String,
    /// In the folder [`SOUNDS`] of the show.
    pub file: String,
    /// In dB. At 0 it is as loud as the voices.
    pub gain: f32,
    pub seconds: f64,
}

pub const SOUNDS: &str = "sounds";

/// A clip at one moment of a take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    /// Seconds from the start of the recording.
    pub at: f64,
    /// Its seconds are those that are heard.
    pub clip: Clip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpisodeInfo {
    /// Never changes, so that podcast apps recognize the episode.
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub notes: String,
    /// Names of AI co-hosts that helped while it was recorded. Listeners are told.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai: Vec<String>,
    /// For the teleprompter. Listeners never see it.
    #[serde(default)]
    pub script: String,
    /// For who has a script of their own, by their number.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scripts: BTreeMap<String, String>,
    pub created: ZonedDateTime,
    /// The show in segments, as it is planned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rundown: Vec<Segment>,
    #[serde(default)]
    pub takes: Vec<Take>,
    /// Without the music of the show.
    #[serde(default)]
    pub bare: bool,
    /// What the MP3 was made from.
    #[serde(default)]
    pub made: Option<Made>,
    /// What the video was made from.
    #[serde(default)]
    pub movie: Option<Made>,
    /// What the smaller video for the web was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<Made>,
    /// Set only after the server confirmed the upload.
    #[serde(default)]
    pub published: Option<Published>,
}

/// A recording that several PodBooths made at the same time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Joint {
    pub recording: String,
    /// Key of the hostmaster who asked for it. Empty if that was us.
    pub host: String,
    /// When our sound began and ended, on the clock of the hostmaster. 0 if it isn't known.
    pub began: f64,
    pub ended: f64,
    /// For the hostmaster: who else was there, by the key of their PodBooth.
    pub others: BTreeMap<String, String>,
    /// For the hostmaster: when they were muted, in seconds of our take.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub muted: BTreeMap<String, Vec<Span>>,
}

/// One recording: a file for each microphone, all of the same moment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Take {
    pub number: u32,
    pub rate: u32,
    #[serde(default)]
    pub frames: u64,
    /// False while recording. Still false on the next start means that we crashed.
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// What listeners don't hear, in seconds from the start. The recordings keep it.
    #[serde(default)]
    cuts: Vec<Span>,
    /// Seconds.
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default)]
    pub cues: Vec<Cue>,
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub films: Vec<Film>,
    /// Changes of the camera that viewers see.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    angles: Vec<Angle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<Joint>,
}

impl Take {
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.rate.max(1))
    }

    /// Sorted, and never touching each other.
    pub fn cuts(&self) -> &[Span] {
        &self.cuts
    }

    /// Leaves a part out. False, and nothing changes, if nothing would remain.
    pub fn cut(&mut self, (from, to): Span) -> bool {
        let before = self.cuts.clone();
        self.cuts.push((from, to));
        self.tidy();
        let some = !self.pieces().is_empty();
        if !some {
            self.cuts = before;
        }
        some
    }

    /// Takes a part back in.
    pub fn restore(&mut self, (from, to): Span) {
        let around = |(a, b): Span| [(a, b.min(from)), (a.max(to), b)];
        self.cuts = std::mem::take(&mut self.cuts).into_iter().flat_map(around).collect();
        self.tidy();
    }

    /// What remains between the cuts.
    pub fn pieces(&self) -> Vec<Span> {
        let (mut pieces, mut at) = (Vec::new(), 0.0);
        for (from, to) in &self.cuts {
            pieces.push((at, *from));
            at = *to;
        }
        pieces.push((at, self.seconds()));
        pieces.retain(|(a, b)| b - a >= SHORTEST);
        pieces
    }

    pub fn kept_seconds(&self) -> f64 {
        self.pieces().iter().map(|(a, b)| b - a).sum()
    }

    fn tidy(&mut self) {
        let end = self.seconds();
        let mut cuts = std::mem::take(&mut self.cuts);
        cuts.iter_mut().for_each(|(a, b)| (*a, *b) = (a.max(0.0), b.min(end)));
        cuts.retain(|(a, b)| b - a > 0.001);
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (mut from, mut to) in cuts {
            // Nobody hears a piece this short, except as a click.
            if from < SHORTEST {
                from = 0.0;
            }
            if to > end - SHORTEST {
                to = end;
            }
            match self.cuts.last_mut() {
                Some(last) if from < last.1 + SHORTEST => last.1 = last.1.max(to),
                _ => self.cuts.push((from, to)),
            }
        }
    }
}

/// From and to, in seconds.
pub type Span = (f64, f64);
/// Seconds that a piece between two cuts has at least.
const SHORTEST: f64 = 0.05;

/// Tells whether an MP3 still is what the editor shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub take: u32,
    pub seconds: f64,
    /// Everything that went into it, as a number. See [`Episode::recipe`].
    #[serde(default)]
    pub recipe: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    /// Name of the file in the folder of the episode.
    pub file: String,
    #[serde(default)]
    pub voice: Voice,
    /// Of another PodBooth: its key, and the name of the file there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<(String, String)>,
}

/// What a camera recorded, without sound. One that was interrupted continues in another film.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Film {
    /// Who or what it shows.
    pub name: String,
    /// Id of the camera.
    pub camera: String,
    /// Name of the file in the folder of the episode.
    pub file: String,
    /// Where its first picture belongs, in seconds of the take. Slightly before 0 if the camera was faster.
    pub at: f64,
    /// 0 if it isn't known, after a crash.
    pub seconds: f64,
}

/// How a microphone sounds in the episode. The recording stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub mute: bool,
    /// In dB.
    pub gain: f32,
    /// Removes rumble below the voice.
    pub low_cut: bool,
    /// Brings the voice to the same level as the others, and holds back loud moments.
    pub even: bool,
    /// How much of the noise goes, from 0 to 1.
    pub noise: f32,
    /// Where it is heard: -1 is left, 0 the middle, 1 right.
    pub side: f32,
    /// Silent there, in seconds of the take: coughs, and words behind the scenes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hushed: Vec<Span>,
}

/// With a name, it is a chapter for listeners.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "AnyMarker")]
pub struct Marker {
    /// Seconds from the start of the recording.
    pub at: f64,
    pub name: String,
}

/// The first version only noted the seconds.
#[derive(Deserialize)]
#[serde(untagged)]
enum AnyMarker {
    At(f64),
    Named { at: f64, name: String },
}

impl From<AnyMarker> for Marker {
    fn from(m: AnyMarker) -> Self {
        match m {
            AnyMarker::At(at) => Self { at, name: String::new() },
            AnyMarker::Named { at, name } => Self { at, name },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Published {
    pub date: ZonedDateTime,
    pub file: String,
    pub bytes: u64,
    pub seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<PublishedVideo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublishedVideo {
    pub file: String,
    pub bytes: u64,
}

/// The videos that can be made of an episode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// For places that compress it again, such as YouTube.
    Full,
    /// Small enough to play from one's own server.
    Web,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Show {
    pub folder: PathBuf,
    pub info: ShowInfo,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    pub folder: PathBuf,
    pub info: EpisodeInfo,
}

const SHOW: &str = "show.toml";
const EPISODE: &str = "episode.toml";

impl Show {
    pub fn sound(&self, file: &str) -> PathBuf {
        self.folder.join(SOUNDS).join(file)
    }

    /// Finds one of its sounds by its file.
    pub fn clip(&self, file: &str) -> Option<&Clip> {
        self.info.sounds.iter().find(|c| c.file == file && !file.is_empty())
    }

    pub fn create(library: &Path, info: ShowInfo) -> Result<Self> {
        ensure!(!info.title.trim().is_empty(), "the show needs a name");
        let folder = new_folder(library, &slug(&info.title))?;
        let show = Self { folder, info };
        show.save()?;
        Ok(show)
    }

    pub fn save(&self) -> Result<()> {
        save(&self.folder.join(SHOW), &self.info)
    }

    /// Every show in the library by name, and what could not be read.
    pub fn all(library: &Path) -> (Vec<Self>, Vec<String>) {
        let (mut shows, problems) = read_all(library, SHOW, |folder, info| Self { folder, info });
        shows.sort_by_key(|s| s.info.title.to_lowercase());
        (shows, problems)
    }

    /// Newest first.
    pub fn episodes(&self) -> (Vec<Episode>, Vec<String>) {
        let (mut all, problems) = read_all(&self.folder, EPISODE, |folder, info| Episode { folder, info });
        all.sort_by(|a, b| b.info.number.cmp(&a.info.number).then(b.info.created.cmp(&a.info.created)));
        (all, problems)
    }

    pub fn add_episode(&self, title: &str) -> Result<Episode> {
        ensure!(!title.trim().is_empty(), "the episode needs a title");
        let number = self.episodes().0.iter().map(|e| e.info.number).max().unwrap_or(0) + 1;
        let folder = new_folder(&self.folder, &format!("{number:03}-{}", slug(title)))?;
        let created = ZonedDateTime::now();
        let info = EpisodeInfo {
            id: format!("podbooth-{}-{number}", created.timestamp().as_millisecond()),
            title: title.trim().to_owned(),
            number,
            notes: String::new(),
            ai: Vec::new(),
            script: String::new(),
            scripts: BTreeMap::new(),
            created,
            rundown: Vec::new(),
            takes: Vec::new(),
            bare: false,
            made: None,
            movie: None,
            web: None,
            published: None,
        };
        let episode = Episode { folder, info };
        episode.save()?;
        Ok(episode)
    }
}

impl EpisodeInfo {
    /// What listeners are told about an AI that helped.
    pub fn about_ai(&self) -> Option<String> {
        let (last, before) = self.ai.split_last()?;
        Some(match before {
            [] => format!("{last}, who helped with this episode, is an AI."),
            _ => format!("{} and {last}, who helped with this episode, are AIs.", before.join(", ")),
        })
    }

    /// The notes as listeners get them.
    pub fn public_notes(&self) -> String {
        match self.about_ai() {
            None => self.notes.clone(),
            Some(ai) if self.notes.trim().is_empty() => ai,
            Some(ai) => format!("{}\n\n{ai}", self.notes.trim_end()),
        }
    }
}

impl Episode {
    pub fn save(&self) -> Result<()> {
        save(&self.folder.join(EPISODE), &self.info)
    }

    /// Notes a take before it starts, so that a crash can't lose track of its files.
    pub fn begin_take(&mut self, rate: u32, names: &[String]) -> Result<&Take> {
        let mut number = self.info.takes.iter().map(|t| t.number).max().unwrap_or(0) + 1;
        let file = |number: u32, i: usize, name: &str| format!("take-{number:02}-{}-{}.wav", i + 1, slug(name));
        // A file nobody knows about is left alone.
        while names.iter().enumerate().any(|(i, n)| self.folder.join(file(number, i, n)).exists()) {
            number += 1;
        }
        let tracks = names.iter().enumerate();
        let tracks = tracks
            .map(|(i, name)| Track { name: name.clone(), file: file(number, i, name), voice: Voice::default(), from: None })
            .collect();
        self.info.takes.push(Take { number, rate, tracks, ..Take::default() });
        self.save()?;
        self.info.takes.last().context("the take was not added")
    }

    /// A free name for a track that joins a take later.
    pub fn track_file(&self, take: &Take, name: &str) -> String {
        let file = |i: usize| format!("take-{:02}-{i}-{}.wav", take.number, slug(name));
        let taken = |f: &String| take.tracks.iter().any(|t| t.file == *f) || self.folder.join(f).exists();
        (take.tracks.len() + 1..).map(file).find(|f| !taken(f)).unwrap_or_default()
    }

    /// A new film of the last take. Its file is still to be written.
    pub fn begin_film(&mut self, name: &str, camera: &str) -> Result<PathBuf> {
        let take = self.info.takes.last_mut().context("there is no take")?;
        let first = format!("take-{:02}-camera-{}", take.number, slug(name));
        let names = std::iter::once(format!("{first}.mov")).chain((2..).map(|i| format!("{first}-{i}.mov")));
        let taken = |file: &String| take.films.iter().any(|f| f.file == *file) || self.folder.join(file).exists();
        let file = names.into_iter().find(|f| !taken(f)).context("there is no free name")?;
        let path = self.folder.join(&file);
        take.films.push(Film { name: name.to_owned(), camera: camera.to_owned(), file, ..Film::default() });
        self.save()?;
        Ok(path)
    }

    pub fn paths(&self, take: &Take) -> Vec<PathBuf> {
        take.tracks.iter().map(|t| self.folder.join(&t.file)).collect()
    }

    /// Whether there is an MP3 of this take as it is now.
    pub fn is_made_from(&self, show: &ShowInfo, take: &Take) -> bool {
        let same = |m: &Made| m.take == take.number && m.recipe == self.recipe(show, take);
        self.info.made.as_ref().is_some_and(same) && self.export().is_file()
    }

    /// The same for the video.
    pub fn is_filmed_from(&self, show: &ShowInfo, take: &Take, format: Format) -> bool {
        let same = |m: &Made| m.take == take.number && m.recipe == self.movie_recipe(show, take, format);
        let made = match format {
            Format::Full => &self.info.movie,
            Format::Web => &self.info.web,
        };
        made.as_ref().is_some_and(same) && self.movie(format).is_file()
    }

    pub fn movie_recipe(&self, show: &ShowInfo, take: &Take, format: Format) -> String {
        let kind = match format {
            Format::Full => "1080p30 with names",
            Format::Web => "720p30 with names",
        };
        let names = (!show.nameless).then(|| take.cameras().iter().map(|(_, n)| show.person(n)).collect::<Vec<_>>());
        hash(&format!("{:?}", (kind, self.recipe(show, take), &take.films, take.angles(), names)))
    }

    /// Changes with anything that is heard or shown in the MP3.
    pub fn recipe(&self, show: &ShowInfo, take: &Take) -> String {
        let info = &self.info;
        let chapters: Vec<_> = take.markers.iter().filter(|m| !m.name.trim().is_empty()).collect();
        let voices: Vec<_> = take.tracks.iter().map(|t| (&t.file, &t.voice)).collect();
        let used = |f: &String| !f.is_empty() && !info.bare;
        let files = [&show.music.intro, &show.music.outro, &show.music.background].map(|f| used(f).then_some(f));
        let clips: Vec<_> = files.iter().map(|f| show.sounds.iter().find(|c| Some(&c.file) == *f)).collect();
        let clips = clips.iter().map(|c| c.map(|c| (&c.file, c.gain))).collect::<Vec<_>>();
        let cues: Vec<_> = take.cues.iter().map(|c| (c.at, &c.clip.file, c.clip.gain, c.clip.seconds)).collect();
        let sound = (&take.cuts, take.fade_in, take.fade_out, voices, chapters, clips, show.music.overlap, cues);
        // The first word stands for how files are made: another one makes every older file outdated.
        let all = format!(
            "{:?}",
            ("stereo", sound, &info.title, info.number, info.public_notes(), &show.title, &show.author, &show.cover)
        );
        // Files from before there were such moments are still good.
        let all = all.replace(", hushed: []", "");
        hash(&all)
    }

    /// The finished file, whether it exists yet or not.
    pub fn movie(&self, format: Format) -> PathBuf {
        self.export().with_extension(match format {
            Format::Full => "mp4",
            Format::Web => "web.mp4",
        })
    }

    pub fn export(&self) -> PathBuf {
        self.folder.join(format!("{:03}-{}.mp3", self.info.number, slug(&self.info.title)))
    }
}

/// FNV-1a: the same in every version of Rust.
fn hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}")
}

/// A name that is safe in every file system and in web addresses.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "untitled".to_owned() } else { out.to_owned() }
}

fn new_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    for n in 1..1000 {
        let folder = parent.join(if n == 1 { name.to_owned() } else { format!("{name}-{n}") });
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("creating {}", folder.display())),
        }
    }
    anyhow::bail!("there are too many folders named {name}")
}

/// Keeps a second copy of the program away from the same shows, for as long as it is held. The
/// system lets go of it when the program ends, however that happens.
pub fn lock(folder: &Path) -> Result<fs::File> {
    fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let file = fs::File::create(folder.join("open.lock"))?;
    file.try_lock().map_err(|_| anyhow::anyhow!("PodBooth is already open with the shows in {}", folder.display()))?;
    Ok(file)
}

/// Writes beside the old file and then takes its place, so a crash leaves one of the two whole.
pub fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let text = toml::to_string_pretty(value)?;
    let new = path.with_extension("toml.new");
    let write = || -> std::io::Result<()> {
        let mut file = fs::File::create(&new)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&new, path)
    };
    write().with_context(|| format!("saving {}", path.display()))
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("{} has a mistake in it", path.display()))
}

fn read_all<I: DeserializeOwned, T>(parent: &Path, name: &str, make: impl Fn(PathBuf, I) -> T) -> (Vec<T>, Vec<String>) {
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let folder = entry.path();
        if folder.join(name).is_file() {
            match load(&folder.join(name)) {
                Ok(info) => found.push(make(folder, info)),
                Err(e) => problems.push(format!("{e:#}")),
            }
        }
    }
    (found, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("podbooth-core-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn cuts_join_and_come_back() {
        let mut take = Take { rate: 1000, frames: 10_000, ..Take::default() };
        assert!(take.cut((2.0, 3.0)) && take.cut((5.0, 6.0)) && take.cut((2.5, 4.0)));
        assert_eq!(take.cuts(), [(2.0, 4.0), (5.0, 6.0)]);
        assert_eq!(take.pieces(), [(0.0, 2.0), (4.0, 5.0), (6.0, 10.0)]);
        assert!((take.kept_seconds() - 7.0).abs() < 1e-9);
        // Slivers at the ends and between cuts go too.
        assert!(take.cut((0.02, 0.5)) && take.cut((4.02, 4.98)) && take.cut((9.0, 99.0)));
        assert_eq!(take.cuts(), [(0.0, 0.5), (2.0, 6.0), (9.0, 10.0)]);
        take.restore((3.0, 9.5));
        assert_eq!(take.cuts(), [(0.0, 0.5), (2.0, 3.0), (9.5, 10.0)]);
        let before = take.clone();
        assert!(!take.cut((0.0, 10.0)));
        assert_eq!(take, before);
    }

    #[test]
    fn markers_of_the_first_version_are_read() {
        let take: Take = toml::from_str("number = 1\nrate = 48000\nmarkers = [1.5, 2]\ntracks = []").unwrap();
        assert_eq!(take.markers.iter().map(|m| m.at).collect::<Vec<_>>(), [1.5, 2.0]);
        let named = Take { markers: vec![Marker { at: 3.0, name: "Intro".into() }], ..take };
        assert_eq!(toml::from_str::<Take>(&toml::to_string(&named).unwrap()).unwrap(), named);
    }

    #[test]
    fn slugs_are_safe() {
        assert_eq!(slug("Rock & Roll: Live!"), "rock-roll-live");
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert_eq!(slug("日本"), "untitled");
        assert!(slug(&"a".repeat(500)).len() <= 48);
    }

    #[test]
    fn everything_comes_back_from_disk() {
        let library = library("roundtrip");
        let info = ShowInfo { title: "Night \"Shift\"".into(), author: "Dave".into(), ..ShowInfo::default() };
        let show = Show::create(&library, info.clone()).unwrap();
        // The same name gets a folder of its own.
        assert_ne!(Show::create(&library, info).unwrap().folder, show.folder);
        let mut episode = show.add_episode("Pilot").unwrap();
        episode.begin_take(48_000, &["Host".into(), "Guest".into()]).unwrap();
        let second = show.add_episode("Two").unwrap();
        assert_eq!(second.info.number, 2);
        let (read, problems) = show.episodes();
        assert!(problems.is_empty());
        assert_eq!(read, vec![second, episode.clone()]);
        assert_eq!(episode.info.takes[0].tracks[1].file, "take-01-2-guest.wav");
        fs::write(episode.folder.join(EPISODE), "title = ").unwrap();
        assert_eq!(show.episodes().1.len(), 1, "a damaged file is reported, not hidden");
        fs::remove_dir_all(library).unwrap();
    }

    #[test]
    fn only_one_program_opens_the_shows() {
        let library = library("lock");
        let first = lock(&library).unwrap();
        assert!(lock(&library).is_err());
        drop(first);
        assert!(lock(&library).is_ok());
        fs::remove_dir_all(library).unwrap();
    }

    #[test]
    fn a_take_never_reuses_a_file() {
        let library = library("reuse");
        let show = Show::create(&library, ShowInfo { title: "S".into(), ..ShowInfo::default() }).unwrap();
        let mut episode = show.add_episode("E").unwrap();
        fs::write(episode.folder.join("take-01-1-host.wav"), "x").unwrap();
        assert_eq!(episode.begin_take(48_000, &["Host".into()]).unwrap().number, 2);
        // Two cameras of the same name, and a file nobody knows about.
        fs::write(episode.folder.join("take-02-camera-host-2.mov"), "x").unwrap();
        let names = [0, 1].map(|_| episode.begin_film("Host", "1").unwrap().file_name().unwrap().to_owned());
        assert_eq!(names, ["take-02-camera-host.mov", "take-02-camera-host-3.mov"]);
        assert_eq!(show.episodes().0, vec![episode], "films are saved");
        fs::remove_dir_all(library).unwrap();
    }
}
