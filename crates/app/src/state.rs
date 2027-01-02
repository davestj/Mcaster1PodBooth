// SPDX-License-Identifier: GPL-3.0-or-later
//! Everything the window shows, and what its buttons do. Knows nothing about drawing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use podbooth_audio::{Device, Event, Input, InputFormat, InputSettings, Monitor, Part, Player, Shot, watch_inputs};
use podbooth_codecs::{Finished, Sound, TakeReader, after_cuts};
use podbooth_core::{Clip, Cue, Episode, Film, Format, Made, Marker, Show, ShowInfo, Span, Take, load, save};
use podbooth_publish::{Secret, Server, Trust};
use serde::{Deserialize, Serialize};

use crate::backstage::Backstage;
use crate::booths::Booths;
use crate::cameras::{self, Cameras, Choice, Eye, Filming, Sight};
use crate::cohost::{self, Cohost};
use crate::cover::Cover;
use crate::live::Live;
use crate::prefs::{Page, Prefs};
use crate::prompter::{self, Prompter, Reading};
use crate::rundown::Rundown;
use crate::screens::{self, Screen};
use crate::studio::Studio;
use crate::together::Together;
use crate::wizard::Wizard;
use crate::work::{self, Job, Sent, Shipment};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Room {
    #[default]
    Plan,
    Record,
    Edit,
    Publish,
}

impl Room {
    pub const ALL: [Self; 4] = [Self::Plan, Self::Record, Self::Edit, Self::Publish];

    pub fn label(self) -> &'static str {
        ["Plan", "Record", "Edit", "Publish"][self as usize]
    }

    pub fn from_option(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.label().eq_ignore_ascii_case(name))
    }
}

/// What is recorded together: a name, and one input or the two of a stereo track.
pub fn tracks(mics: &[Mic]) -> Vec<(String, Vec<usize>)> {
    let (mut all, mut i) = (Vec::new(), 0);
    while let Some(mic) = mics.get(i) {
        let count = mic.inputs(i, mics.len());
        if mic.on {
            all.push((mic.name.clone(), (i..i + count).collect()));
        }
        i += count;
    }
    all
}

/// One microphone: an input of the device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mic {
    pub on: bool,
    pub name: String,
    /// It is the left side, and the next input the right one.
    #[serde(default)]
    pub stereo: bool,
}

impl Mic {
    /// How many inputs it takes, as number `i` of `count`.
    pub fn inputs(&self, i: usize, count: usize) -> usize {
        if self.stereo && i + 1 < count { 2 } else { 1 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Id of a device. `None` is the system's choice.
    pub input: Option<String>,
    /// Where everything is heard. The same.
    pub output: Option<String>,
    /// Where the shows are, if not in the usual folder.
    pub library: Option<PathBuf>,
    /// Whether to ask for a new version at the start.
    pub check_updates: bool,
    /// For every device that was used, by id.
    pub mics: BTreeMap<String, Vec<Mic>>,
    /// Folder of the last show.
    pub show: Option<PathBuf>,
    pub scale: f32,
    pub still: bool,
    pub plain: bool,
    /// Whether the microphones are heard while recording, and how loud, in dB.
    pub hear: bool,
    pub hear_gain: f32,
    /// How loud the others in the show are, in dB.
    pub others_gain: f32,
    /// Not chosen: on with loudspeakers.
    pub remove_echo: Option<bool>,
    pub ai: cohost::Settings,
    pub prompter: prompter::Settings,
    /// For every camera that was used, by id.
    pub cameras: BTreeMap<String, Choice>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            library: None,
            check_updates: false,
            mics: BTreeMap::new(),
            show: None,
            scale: 1.0,
            still: false,
            plain: false,
            hear: false,
            hear_gain: 0.0,
            others_gain: 0.0,
            remove_echo: None,
            ai: cohost::Settings::default(),
            prompter: prompter::Settings::default(),
            cameras: BTreeMap::new(),
        }
    }
}

pub struct News {
    pub text: String,
    pub bad: bool,
    /// When it was first shown: a slow start must not use up its time.
    since: Option<Instant>,
}

#[derive(Default)]
pub enum Recorder {
    #[default]
    Off,
    Opening,
    Ready(InputFormat),
    Recording(InputFormat),
    /// Until the files are complete.
    Saving(InputFormat),
    Broken(String),
}

/// A level, and the highest one of the last moments.
#[derive(Debug, Clone, Copy, Default)]
pub struct Level {
    pub now: f32,
    pub held: f32,
    since: Option<Instant>,
}

impl Level {
    fn feed(&mut self, peak: f32, seconds: f32) {
        // Falls by 24 dB a second.
        self.now = peak.max(self.now * 10f32.powf(-1.2 * seconds));
        if peak >= self.held || self.since.is_none_or(|s| s.elapsed() > Duration::from_millis(1500)) {
            (self.held, self.since) = (self.now, Some(Instant::now()));
        }
    }
}

pub struct State {
    /// Of the settings.
    pub folder: PathBuf,
    /// Of the shows, if no other was chosen.
    usual: PathBuf,
    pub settings: Settings,
    saved: Settings,
    pub room: Room,
    pub news: Option<News>,

    pub shows: Vec<Show>,
    pub show: Option<usize>,
    pub episodes: Vec<Episode>,
    pub episode: Option<usize>,
    pub new_show: Option<ShowInfo>,
    pub new_episode: Option<String>,
    /// The picture of the show.
    pub cover: Option<Cover>,
    painting: Option<Job<Result<Cover>>>,
    /// The picture on its way is a new one.
    pub new_cover: bool,
    /// Since when something typed waits to be saved.
    changed: Option<Instant>,

    devices: Option<Receiver<Result<Vec<Device>>>>,
    pub inputs: Vec<Device>,
    /// Only for this run.
    pub forced_input: Option<String>,
    /// Where everything is heard, only for this run.
    pub forced_output: Option<String>,
    pub input: Option<Input>,
    monitor: Option<Monitor>,
    /// The input was opened with a short delay.
    quick: bool,
    pub recorder: Recorder,
    pub levels: Vec<Level>,
    /// Stops by itself after so many seconds.
    pub record_for: Option<f64>,
    pub prompter: Prompter,
    pub wizard: Option<Wizard>,
    pub prefs: Prefs,
    pub studio: Studio,
    pub booths: Booths,
    pub backstage: Backstage,
    pub cohost: Cohost,
    pub live: Live,
    pub together: Together,
    pub rundown: Rundown,
    pub cameras: Cameras,
    /// Height of what is below the booth in Record.
    pub desk: f32,

    /// Number of the take that is shown.
    pub take: Option<u32>,
    pub outlines: Vec<Vec<f32>>,
    /// The cameras of that take, while they are looked at.
    pub screens: Vec<Screen>,
    outlining: Option<Job<Vec<Vec<f32>>>>,
    player: Option<Player>,
    pub at: f64,
    played: f32,
    /// Seconds of the take that fill the window.
    pub view: Span,
    pub selection: Option<Span>,
    undo: Vec<Take>,
    redo: Vec<Take>,
    last_change: Option<(String, Instant)>,
    /// What plays is from before a change.
    replay: Option<Instant>,

    pub finishing: Option<Job<Result<Finished>>>,
    pub importing: Option<Importing>,
    shots: Vec<Pressed>,

    making: Option<Made>,
    /// The video on its way, and the finished one.
    pub shooting: Option<(Job<Result<Finished>>, Made, Format)>,
    pub movie: Option<Finished>,
    pub finished: Option<Finished>,
    pub server: Server,
    pub secret: Secret,
    pub sending: Option<Job<Sent>>,
    /// What publishing is about to send, until it has arrived.
    pub plan: Option<Plan>,
    /// Fingerprint that the user has to look at.
    pub question: Option<String>,
    pub public: Option<Result<Vec<String>, String>>,
}

/// Publishing in one go: files that are missing or outdated are made first.
pub struct Plan {
    /// Recipes of the MP3 and of the video. If they change underway, nothing is sent.
    recipes: (String, Option<String>),
    accepted: Option<String>,
    /// The server lets us in.
    welcome: bool,
}

type Importing = Job<(PathBuf, Vec<Result<Clip>>)>;

/// A sound of the soundboard while it is heard.
struct Pressed {
    clip: Clip,
    shot: Shot,
    /// Which of the cues of the running take it is.
    cue: Option<usize>,
    /// Belongs into the take.
    live: bool,
}

/// Bars for each second in the drawing of a track.
pub const DETAIL: f64 = 100.0;
/// Seconds that are shown at least.
const CLOSEST: f64 = 0.5;
const SERVER: &str = "server.toml";

impl State {
    #[cfg(test)]
    pub fn new(folder: PathBuf) -> Self {
        let shows = folder.join("Shows");
        Self::at(folder, shows, None)
    }

    /// With the settings in `folder`, and the shows in `usual` unless the settings name another place.
    pub fn at(folder: PathBuf, usual: PathBuf, shared: Option<&Path>) -> Self {
        let mut problem = None;
        let file = folder.join("settings.toml");
        let mut settings: Settings = if file.exists() {
            load(&file).unwrap_or_else(|e| {
                problem = Some(format!("{e:#}"));
                Settings::default()
            })
        } else {
            Settings::default()
        };
        settings.prompter.tidy();
        let mut state = Self {
            saved: settings.clone(),
            settings,
            room: Room::Plan,
            news: None,
            shows: Vec::new(),
            show: None,
            episodes: Vec::new(),
            episode: None,
            new_show: None,
            new_episode: None,
            cover: None,
            painting: None,
            new_cover: false,
            changed: None,
            devices: None,
            inputs: Vec::new(),
            forced_input: None,
            forced_output: None,
            input: None,
            monitor: None,
            quick: false,
            recorder: Recorder::Off,
            levels: Vec::new(),
            record_for: None,
            prompter: Prompter::default(),
            wizard: None,
            prefs: Prefs::default(),
            studio: Studio::new(&folder),
            booths: Booths::new(&folder, shared),
            backstage: Backstage::default(),
            cohost: Cohost::default(),
            live: Live::default(),
            together: Together::default(),
            rundown: Rundown::default(),
            cameras: Cameras::default(),
            desk: 240.0,
            take: None,
            outlines: Vec::new(),
            screens: Vec::new(),
            outlining: None,
            player: None,
            at: 0.0,
            played: 0.0,
            view: (0.0, 1.0),
            selection: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_change: None,
            replay: None,
            finishing: None,
            importing: None,
            shots: Vec::new(),
            making: None,
            shooting: None,
            movie: None,
            finished: None,
            server: Server::default(),
            secret: Secret::default(),
            sending: None,
            plan: None,
            question: None,
            public: None,
            folder,
            usual,
        };
        if let Some(problem) =
            problem.or_else(|| state.studio.problem().map(str::to_owned)).or_else(|| state.booths.net.problem.clone())
        {
            state.tell(problem, true);
        }
        state.load_shows();
        if state.settings.check_updates {
            state.prefs.ask(true);
        }
        state
    }

    fn load_shows(&mut self) {
        if let Some(library) = self.settings.library.as_ref().filter(|l| !l.is_dir()) {
            let text = format!("The folder of your shows isn't there: {}. Is its disk connected?", library.display());
            self.tell(text, true);
        }
        let (shows, problems) = Show::all(&self.library());
        self.shows = shows;
        if let Some(problem) = problems.first() {
            self.tell(problem.clone(), true);
        }
        let last = self.shows.iter().position(|s| Some(&s.folder) == self.settings.show.as_ref());
        match last.or((!self.shows.is_empty()).then_some(0)) {
            Some(i) => self.open_show(i),
            None => self.new_show = Some(ShowInfo::default()),
        }
    }

    pub fn library(&self) -> PathBuf {
        self.settings.library.clone().unwrap_or_else(|| self.usual.clone())
    }

    /// Goes on in another folder, `None` for the usual one. Moves and deletes nothing.
    pub fn choose_library(&mut self, library: Option<PathBuf>) {
        if self.busy() || self.importing.is_some() || self.arrives() {
            return self.tell("The folder can be changed when everything is done that still runs", true);
        }
        self.flush();
        self.end_rundown();
        self.silence();
        self.player = None;
        (self.show, self.episode, self.episodes) = (None, None, Vec::new());
        (self.new_show, self.new_episode) = (None, None);
        (self.cover, self.painting, self.finished, self.movie, self.public) = (None, None, None, None, None);
        (self.server, self.secret) = (Server::default(), Secret::default());
        self.show_take(None);
        self.settings.library = library;
        self.load_shows();
    }

    pub fn output(&self) -> Option<String> {
        self.forced_output.clone().or_else(|| self.settings.output.clone())
    }

    /// Whatever is heard now goes on there.
    pub fn choose_output(&mut self, id: Option<String>) {
        if self.recording() {
            return;
        }
        (self.settings.output, self.forced_output) = (id, None);
        self.silence();
        self.monitor = None;
        self.live.change_ear();
        self.go_to(self.at);
    }

    pub fn tell(&mut self, text: impl Into<String>, bad: bool) {
        self.news = Some(News { text: text.into(), bad, since: None });
    }

    /// Shows what went wrong, if anything did.
    pub fn attempt<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                self.tell(format!("{e:#}"), true);
                None
            }
        }
    }

    // Shows and episodes

    pub fn show(&self) -> Option<&Show> {
        self.shows.get(self.show?)
    }

    pub fn episode(&self) -> Option<&Episode> {
        self.episodes.get(self.episode?)
    }

    /// Nothing may move to another episode while something belongs to this one.
    pub fn busy(&self) -> bool {
        self.recording() || self.finishing.is_some() || self.shooting.is_some() || self.sending.is_some() || self.new_cover
    }

    pub fn choose_cover(&mut self, from: PathBuf) {
        let Some(folder) = self.show().map(|s| s.folder.clone()) else { return };
        if !self.busy() {
            self.cover = None;
            self.painting = Some(work::new_cover(from, folder));
            self.new_cover = true;
        }
    }

    fn painted(&mut self, cover: Result<Cover>) {
        let cover = self.attempt(cover);
        let Some(show) = self.show.and_then(|i| self.shows.get_mut(i)) else { return };
        let Some(cover) = cover else {
            // The one from before is still there.
            if !show.info.cover.is_empty() && show.folder.join(&show.info.cover).is_file() {
                self.painting = Some(work::cover(show.folder.clone(), show.info.cover.clone()));
            }
            return;
        };
        if show.info.cover != cover.file {
            let old = std::mem::replace(&mut show.info.cover, cover.file.clone());
            let saved = show.save();
            let old = (!old.is_empty()).then(|| show.folder.join(old));
            if self.attempt(saved).is_some()
                && let Some(old) = old
            {
                // Our own copy, which nothing names any more.
                let _ = std::fs::remove_file(old);
            }
        }
        self.cover = Some(cover);
    }

    pub fn open_show(&mut self, i: usize) {
        if self.busy() || i >= self.shows.len() {
            return;
        }
        self.flush();
        self.show = Some(i);
        let show = self.shows[i].clone();
        self.settings.show = Some(show.folder.clone());
        let (episodes, problems) = show.episodes();
        self.episodes = episodes;
        if let Some(problem) = problems.first() {
            self.tell(problem.clone(), true);
        }
        let file = show.folder.join(SERVER);
        let server = if file.exists() { self.attempt(load(&file)) } else { None };
        self.server = server.unwrap_or_default();
        self.secret = Secret::default();
        self.cover = None;
        let file = show.info.cover.clone();
        self.painting = (!file.is_empty()).then(|| work::cover(show.folder.clone(), file));
        self.episode = None;
        self.recover();
        if !self.episodes.is_empty() {
            self.open_episode(0);
        }
    }

    pub fn open_episode(&mut self, i: usize) {
        if self.busy() || i >= self.episodes.len() {
            return;
        }
        self.flush();
        self.end_rundown();
        self.episode = Some(i);
        (self.finished, self.movie, self.public) = (None, None, None);
        self.show_take(self.episodes[i].info.takes.last().map(|t| t.number));
    }

    /// Takes that were running when the program or the computer stopped.
    fn recover(&mut self) {
        let mut count = 0;
        let mut problem = None;
        for episode in &mut self.episodes {
            let folder = episode.folder.clone();
            let open = episode.info.takes.iter_mut().filter(|t| !t.complete);
            let mut any = false;
            for take in open {
                let readers = take.tracks.iter().filter_map(|t| TakeReader::open(&folder.join(&t.file)).ok());
                take.frames = readers.map(|r| r.frames).max().unwrap_or(0);
                take.complete = true;
                any = true;
                count += usize::from(take.frames > 0);
            }
            if any {
                episode.info.takes.retain(|t| t.frames > 0);
                problem = episode.save().err().or(problem);
            }
        }
        if let Some(e) = problem {
            self.tell(format!("{e:#}"), true);
        } else if count > 0 {
            let what = if count == 1 { "a recording that was" } else { "recordings that were" };
            self.tell(format!("Rescued {what} interrupted. Nothing up to the last second is lost."), false);
        }
    }

    pub fn create_show(&mut self) {
        let Some(info) = self.new_show.clone() else { return };
        if let Some(show) = self.attempt(Show::create(&self.library(), info)) {
            self.new_show = None;
            self.shows.push(show);
            self.open_show(self.shows.len() - 1);
            self.new_episode = Some(String::new());
        }
    }

    pub fn create_episode(&mut self) {
        let (Some(title), Some(show)) = (self.new_episode.clone(), self.show()) else { return };
        if let Some(episode) = self.attempt(show.add_episode(&title)) {
            self.new_episode = None;
            self.episodes.insert(0, episode);
            self.episode = None;
            self.open_episode(0);
        }
    }

    /// Call after typing in a show, an episode or a server. Saved a moment later.
    pub fn touch(&mut self) {
        self.changed.get_or_insert_with(Instant::now);
    }

    /// Saves what was typed.
    pub fn flush(&mut self) {
        if self.changed.take().is_some() {
            let show = self.show().map_or(Ok(()), |s| s.save().and_then(|()| save(&s.folder.join(SERVER), &self.server)));
            let episode = self.episode().map_or(Ok(()), Episode::save);
            self.attempt(show.and(episode));
        }
        if self.settings != self.saved {
            self.saved = self.settings.clone();
            let result = std::fs::create_dir_all(&self.folder)
                .context("creating the folder for the settings")
                .and_then(|()| save(&self.folder.join("settings.toml"), &self.settings));
            self.attempt(result);
        }
    }

    // Music and jingles

    pub fn add_sounds(&mut self, files: Vec<PathBuf>) {
        let Some(folder) = self.show().map(|s| s.folder.clone()) else { return };
        if self.importing.is_none() && !files.is_empty() {
            self.importing = Some(work::import(files, folder));
        }
    }

    fn imported(&mut self, folder: &PathBuf, clips: Vec<Result<Clip>>) {
        for clip in clips {
            if let (Some(clip), Some(show)) = (self.attempt(clip), self.shows.iter_mut().find(|s| s.folder == *folder)) {
                show.info.sounds.push(clip);
                let saved = show.save();
                self.attempt(saved);
            }
        }
    }

    pub fn show_mut(&mut self) -> Option<&mut Show> {
        self.shows.get_mut(self.show?)
    }

    pub fn heard(&self, file: &str) -> bool {
        self.shots.iter().any(|p| p.clip.file == file)
    }

    /// Plays a sound, or stops it. During a recording it becomes part of the take.
    pub fn press(&mut self, i: usize) {
        let Some(clip) = self.show().and_then(|s| s.info.sounds.get(i)).cloned() else { return };
        if let Some(at) = self.shots.iter().position(|p| p.clip.file == clip.file) {
            let pressed = self.shots.remove(at);
            self.end_cue(&pressed);
            return;
        }
        let path = self.show().map(|s| s.sound(&clip.file)).unwrap_or_default();
        if let Some(shot) = self.attempt(Shot::start(&path, clip.gain, self.output().as_deref())) {
            let live = matches!(self.recorder, Recorder::Recording(_));
            self.shots.push(Pressed { clip, shot, cue: None, live });
        }
    }

    /// It is heard only as long as it was in the booth.
    fn end_cue(&mut self, pressed: &Pressed) {
        let take = self.episode.and_then(|i| self.episodes.get_mut(i)).and_then(|e| e.info.takes.last_mut());
        if let (Some(i), Some(take)) = (pressed.cue, take)
            && let Some(cue) = take.cues.get_mut(i)
        {
            cue.clip.seconds = pressed.shot.seconds().min(cue.clip.seconds);
            self.touch();
        }
    }

    fn silence(&mut self) {
        for pressed in std::mem::take(&mut self.shots) {
            self.end_cue(&pressed);
        }
    }

    fn sounds(&mut self) {
        let now = self.seconds();
        let recording = matches!(self.recorder, Recorder::Recording(_));
        let take = self.episode.and_then(|i| self.episodes.get_mut(i)).and_then(|e| e.info.takes.last_mut());
        if let (true, Some(take)) = (recording, take) {
            for p in self.shots.iter_mut().filter(|p| p.live && p.cue.is_none() && p.shot.seconds() > 0.0) {
                p.cue = Some(take.cues.len());
                take.cues.push(Cue { at: (now - p.shot.seconds() + p.shot.delay()).max(0.0), clip: p.clip.clone() });
                self.changed.get_or_insert_with(Instant::now);
            }
        }
        self.shots.retain(|p| !p.shot.ended());
    }

    pub fn set_bare(&mut self, bare: bool) {
        if let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) {
            episode.info.bare = bare;
            self.touch();
            self.replay = Some(Instant::now());
        }
    }

    /// Puts a sound where the white line is.
    pub fn add_cue(&mut self, i: usize) {
        let Some(clip) = self.show().and_then(|s| s.info.sounds.get(i)).cloned() else { return };
        let at = self.at;
        self.change("", |t| {
            t.cues.push(Cue { at, clip });
            t.cues.sort_by(|a, b| a.at.total_cmp(&b.at));
            true
        });
    }

    // Recording

    pub fn recording(&self) -> bool {
        matches!(self.recorder, Recorder::Recording(_) | Recorder::Saving(_))
    }

    pub fn format(&self) -> Option<&InputFormat> {
        match &self.recorder {
            Recorder::Ready(f) | Recorder::Recording(f) | Recorder::Saving(f) => Some(f),
            _ => None,
        }
    }

    pub fn mics(&mut self) -> &mut Vec<Mic> {
        let id = self.format().map(|f| f.id.clone()).unwrap_or_default();
        self.settings.mics.entry(id).or_default()
    }

    pub fn choose_input(&mut self, id: Option<String>) {
        if !self.recording() {
            (self.settings.input, self.forced_input) = (id, None);
            (self.input, self.recorder) = (None, Recorder::Off);
        }
    }

    pub fn seconds(&self) -> f64 {
        let (Some(input), Some(format)) = (&self.input, self.format()) else { return 0.0 };
        if self.recording() { input.recorded_frames() as f64 / f64::from(format.rate) } else { 0.0 }
    }

    /// Why the button can't be used now.
    pub fn obstacle(&mut self) -> Option<&'static str> {
        if self.episode.is_none() {
            return Some("Make an episode in Plan first");
        }
        if self.finishing.is_some() || self.shooting.is_some() || self.sending.is_some() {
            return Some("Wait until the episode is finished");
        }
        let none = tracks(self.mics()).is_empty();
        let looking = self.cameras.found.is_none() && podbooth_camera::WORKS && self.settings.cameras.values().any(|c| c.on);
        match self.recorder {
            Recorder::Ready(_) if self.cameras.filming() => Some("Saving"),
            Recorder::Ready(_) if looking || self.cameras.waking() => Some("Getting the cameras ready"),
            Recorder::Ready(_) if none => Some("Switch on a microphone"),
            Recorder::Ready(_) | Recorder::Recording(_) => None,
            Recorder::Saving(_) => Some("Saving"),
            Recorder::Broken(_) => Some("Choose another input"),
            Recorder::Off | Recorder::Opening => Some("Getting the microphone ready"),
        }
    }

    pub fn toggle_recording(&mut self) {
        if self.obstacle().is_some() {
            return;
        }
        if let Recorder::Recording(format) = &self.recorder {
            let format = format.clone();
            self.silence();
            if let Some(input) = &self.input {
                input.stop();
                self.recorder = Recorder::Saving(format);
                self.roll(false);
            }
            return;
        }
        let Some(format) = self.format().cloned() else { return };
        let joint = self.joint();
        self.player = None;
        self.shots.clear();
        self.flush();
        let (names, picked): (Vec<String>, Vec<Vec<usize>>) = tracks(self.mics()).into_iter().unzip();
        let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
        let begun = episode.begin_take(format.rate, &names).cloned();
        if let (Some(joint), Some(take)) = (joint, episode.info.takes.last_mut().filter(|_| begun.is_ok())) {
            take.joint = Some(joint);
        }
        let begun = begun.and_then(|take| episode.save().map(|()| take));
        let Some(take) = self.attempt(begun) else { return };
        let Some(paths) = self.episode().map(|e| e.paths(&take)) else { return };
        let parts = paths.into_iter().zip(picked).map(|(path, channels)| Part { path, channels }).collect();
        if let Some(input) = &self.input {
            input.start(parts, self.record_for.map(|s| (s * f64::from(format.rate)) as u64));
            self.recorder = Recorder::Recording(format);
            self.finished = None;
            self.cameras.full = false;
            self.cameras.eyes.iter_mut().for_each(|e| e.tries = 0);
            self.roll(true);
            self.start_rundown();
        }
    }

    /// What each person reads: a script of their own, or the one for everyone.
    pub fn readings(&self) -> Vec<Reading> {
        let info = self.episode().map(|e| &e.info);
        let people = &self.settings.prompter.people;
        let all: Vec<String> = people.iter().map(|p| p.name.clone()).collect();
        let read = |p: &prompter::Person| {
            let own = info.and_then(|i| i.scripts.get(&p.id.to_string())).filter(|s| !s.trim().is_empty());
            let script = own.or(info.map(|i| &i.script)).cloned().unwrap_or_default();
            Reading { script, me: p.name.clone(), all: all.clone() }
        };
        people.iter().map(read).collect()
    }

    /// The teleprompter goes along with the recording.
    fn roll(&self, run: bool) {
        if self.prompter.on && self.settings.prompter.along {
            self.prompter.play(run);
        }
    }

    pub fn add_marker(&mut self) {
        let at = match self.recorder {
            Recorder::Recording(_) => self.seconds(),
            _ if self.room == Room::Edit => self.at,
            _ => return,
        };
        let number = if self.recording() { None } else { self.take };
        let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
        let takes = &mut episode.info.takes;
        let take = match number {
            None => takes.last_mut(),
            Some(n) => takes.iter_mut().find(|t| t.number == n),
        };
        let Some(take) = take else { return };
        take.markers.push(Marker { at, name: String::new() });
        take.markers.sort_by(|a, b| a.at.total_cmp(&b.at));
        let result = episode.save();
        if self.attempt(result).is_some() {
            self.tell(format!("Marker set at {}", crate::parts::time(at)), false);
        }
    }

    pub fn markers(&self) -> usize {
        let take = self.episode().and_then(|e| e.info.takes.last());
        take.filter(|_| self.recording()).map_or(0, |t| t.markers.len())
    }

    fn listen(&mut self, seconds: f32) {
        let wanted = self.room == Room::Record || self.recording() || self.stands_by() || (self.live.on() && !cfg!(test));
        if !wanted {
            (self.input, self.recorder) = (None, Recorder::Off);
        } else if self.input.is_none() && !matches!(self.recorder, Recorder::Broken(_)) {
            let device = self.forced_input.clone().or_else(|| self.settings.input.clone());
            // Not while something plays, see `InputSettings`. `hear` opens it again later.
            self.quick = self.settings.hear && self.quiet();
            self.input = Some(Input::open(InputSettings { device, quick: self.quick, ..Default::default() }));
            self.recorder = Recorder::Opening;
        }
        let Some(input) = &self.input else { return };
        for (i, level) in self.levels.iter_mut().enumerate() {
            level.feed(input.peak(i), seconds);
        }
        while let Some(event) = self.input.as_ref().and_then(Input::poll) {
            match event {
                Event::Ready(format) => {
                    self.live.mouth = false;
                    let count = usize::from(format.inputs);
                    self.levels = vec![Level::default(); count];
                    self.recorder = Recorder::Ready(format);
                    let mics = self.mics();
                    for i in mics.len()..count {
                        // Of an interface with many inputs, the first two are most likely in use.
                        let name = if i == 0 { "Host".to_owned() } else { format!("Guest {i}") };
                        mics.push(Mic { on: i < 2, name, stereo: false });
                    }
                    mics.truncate(count);
                }
                Event::Finished(files) => {
                    if let Recorder::Recording(f) | Recorder::Saving(f) = &self.recorder {
                        self.recorder = Recorder::Ready(f.clone());
                    }
                    self.take_done(&files);
                }
                Event::Failed(e) => {
                    self.tell(e.clone(), true);
                    self.levels.clear();
                    (self.input, self.recorder) = (None, Recorder::Broken(e));
                    break;
                }
            }
        }
    }

    /// Cameras are on only in Record, and only those the user chose.
    fn film(&mut self) {
        let running = matches!(self.recorder, Recorder::Recording(_));
        if self.room != Room::Record && !self.recording() && !self.cameras.filming() {
            (self.cameras.watch, self.cameras.found) = (None, None);
            self.cameras.eyes.drain(..).for_each(|e| cameras::close(e.sight));
            return;
        }
        let watch = self.cameras.watch.get_or_insert_with(podbooth_camera::watch);
        if let Some(found) = watch.try_iter().last() {
            for (i, device) in found.iter().enumerate() {
                // Named like the microphones, so that it's known who is seen when someone talks.
                let name = if i == 0 { "Host".to_owned() } else { format!("Guest {i}") };
                self.settings.cameras.entry(device.id.clone()).or_insert(Choice { on: false, name });
            }
            self.cameras.found = Some(found);
        }
        if !self.recording() && !self.cameras.filming() {
            let wanted: Vec<_> =
                self.cameras.found.iter().flatten().map(|d| d.id.clone()).filter(|id| self.settings.cameras[id].on).collect();
            let (stay, go) = std::mem::take(&mut self.cameras.eyes).into_iter().partition(|e| wanted.contains(&e.id));
            self.cameras.eyes = stay;
            Vec::into_iter(go).for_each(|e| cameras::close(e.sight));
            for id in wanted {
                if self.cameras.eyes.iter().all(|e| e.id != id) {
                    self.cameras.eyes.push(Eye::open(&id));
                }
            }
        }
        if self.cameras.eyes.is_empty() {
            return;
        }
        let folder = self.folder.clone();
        self.cameras.measure(&folder);
        if running && self.cameras.tight() && !self.cameras.full {
            self.cameras.full = true;
            self.tell("The disk is almost full, so the cameras stopped. The sound is still recorded.", true);
        }
        let run = running && !self.cameras.full;
        let sound = self.input.as_ref().and_then(Input::started);
        let mut eyes = std::mem::take(&mut self.cameras.eyes);
        for eye in &mut eyes {
            self.follow_camera(eye, run, sound);
        }
        self.cameras.eyes = eyes;
    }

    fn follow_camera(&mut self, eye: &mut Eye, run: bool, sound: Option<Instant>) {
        let name = self.settings.cameras.get(&eye.id).map(|c| c.name.trim().to_owned()).unwrap_or_default();
        let name = if name.is_empty() { "Camera".to_owned() } else { name };
        // Where the picture belongs, before anything can go wrong.
        if let (Sight::On(camera), Some(film)) = (&eye.sight, &mut eye.film)
            && let (false, Some(picture), Some(sound)) = (film.placed, camera.started(), sound)
        {
            film.placed = true;
            let at = cameras::place(picture, sound);
            self.change_film(&film.file, |f| f.at = at);
        }
        if eye.look() {
            if let Some(film) = eye.film.take() {
                self.end_film(&film.file, None);
            }
            let why = eye.trouble.clone().unwrap_or_default();
            self.tell(format!("{name}: {why}. The sound is still recorded, and we try the camera again."), true);
        }
        let Sight::On(camera) = &eye.sight else { return };
        if let Some(done) = camera.finished()
            && let Some(film) = eye.film.take()
        {
            match done {
                Ok(clip) => {
                    self.end_film(&film.file, Some(clip.seconds));
                    if clip.lost > 0 {
                        self.tell(format!("{name}: {} pictures are missing. The computer was too slow.", clip.lost), true);
                    }
                }
                Err(e) => {
                    self.end_film(&film.file, None);
                    self.tell(format!("{name}: {e}. The sound is not affected."), true);
                }
            }
        }
        if !run {
            if let Some(film) = eye.film.as_mut().filter(|f| !f.stopping) {
                film.stopping = true;
                camera.stop();
            }
        } else if eye.free() {
            eye.tries += 1;
            let begun = match self.episode.and_then(|i| self.episodes.get_mut(i)) {
                Some(episode) => episode.begin_film(&name, &eye.id),
                None => return,
            };
            let Some(path) = self.attempt(begun) else { return };
            let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            match camera.record(&path) {
                Ok(()) => eye.film = Some(Filming { file, stopping: false, placed: false }),
                Err(e) => {
                    self.end_film(&file, None);
                    self.tell(format!("{name}: {e}. The sound is not affected."), true);
                }
            }
        }
    }

    fn change_film(&mut self, file: &str, change: impl FnOnce(&mut Film)) {
        let take = self.episode.and_then(|i| self.episodes.get_mut(i)).and_then(|e| e.info.takes.last_mut());
        if let Some(film) = take.and_then(|t| t.films.iter_mut().find(|f| f.file == file)) {
            change(film);
            self.touch();
        }
    }

    /// Without its length, it stays only if there is something in it.
    fn end_film(&mut self, file: &str, seconds: Option<f64>) {
        if let Some(seconds) = seconds {
            return self.change_film(file, |f| f.seconds = seconds);
        }
        let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
        let empty = std::fs::metadata(episode.folder.join(file)).map_or(0, |m| m.len()) < 50_000;
        if let (true, Some(take)) = (empty, episode.info.takes.last_mut()) {
            take.films.retain(|f| f.file != file);
            self.touch();
        }
    }

    /// Seconds from the microphone to the headphones, while they are heard there.
    pub fn hearing(&self) -> Option<f64> {
        self.monitor.as_ref().map(Monitor::delay)
    }

    /// Nothing of ours plays.
    fn quiet(&self) -> bool {
        self.player.is_none() && self.shots.is_empty() && !self.live.has_ear()
    }

    fn hear(&mut self) {
        if !self.settings.hear || self.input.is_none() {
            self.monitor = None;
            return;
        }
        if self.monitor.is_none() && self.player.is_none() && self.shots.is_empty() && self.format().is_some() {
            // The others come back once we hear ourselves, see `listen_to_others`.
            self.live.close_ear();
        }
        if !self.quick && matches!(self.recorder, Recorder::Ready(_)) && self.quiet() {
            // Open it again, for a shorter delay. A recording is never interrupted for that.
            (self.monitor, self.input, self.recorder) = (None, None, Recorder::Off);
            return;
        }
        let Some(format) = self.format().cloned() else { return };
        if self.monitor.as_ref().is_some_and(Monitor::howled) {
            (self.monitor, self.settings.hear) = (None, false);
            self.tell(
                "The speakers fed the microphone, so we switched \"Hear yourself\" off. Put on headphones and try again.",
                true,
            );
            return;
        }
        if self.monitor.as_ref().is_some_and(Monitor::lost) {
            self.monitor = None;
        }
        let mut picked = [0u64; 2];
        for (_, inputs) in tracks(self.mics()) {
            // The first one is on the left, the last one on the right: of one input, both.
            for (all, input) in picked.iter_mut().zip([inputs.first(), inputs.last()]) {
                *all |= input.and_then(|i| 1u64.checked_shl(*i as u32)).unwrap_or(0);
            }
        }
        let (gain, output) = (self.settings.hear_gain, self.output());
        let Some(input) = &self.input else { return };
        input.hear(picked);
        if let Some(monitor) = &self.monitor {
            return monitor.set_gain(gain);
        }
        if !self.quiet() {
            return;
        }
        let begun = input.monitor(&format, gain, output.as_deref());
        self.monitor = self.attempt(begun);
        // Not again and again.
        self.settings.hear = self.monitor.is_some();
    }

    fn take_done(&mut self, files: &[podbooth_audio::Take]) {
        self.end_rundown();
        self.silence();
        self.end_hushed(files.iter().map(podbooth_audio::Take::seconds).fold(0.0, f64::max));
        let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
        let Some(take) = episode.info.takes.last_mut() else { return };
        (take.frames, take.complete) = (files.iter().map(|f| f.frames).max().unwrap_or(0), true);
        let number = take.number;
        let result = episode.save();
        if self.attempt(result).is_none() {
            return;
        }
        self.joint_done(number, files.first().and_then(podbooth_audio::Take::moments));
        self.show_take(Some(number));
        let lost = files.iter().map(|f| f.lost_frames).max().unwrap_or(0);
        if files.iter().all(|f| f.digital_silence) {
            self.tell(
                "This take is completely silent. Check the microphone, and whether the system allows PodBooth to use it.",
                true,
            );
        } else if lost > 0 {
            self.tell(format!("Take {number} is saved, but {lost} samples are missing. The disk was too slow."), true);
        } else {
            self.tell(format!("Take {number} is saved. Listen to it in Edit."), false);
        }
    }

    // Listening

    pub fn show_take(&mut self, number: Option<u32>) {
        (self.player, self.at, self.take) = (None, 0.0, number);
        (self.last_change, self.replay) = (None, None);
        (self.undo, self.redo, self.selection) = (Vec::new(), Vec::new(), None);
        self.outlines.clear();
        self.screens.clear();
        let length = self.length();
        self.view = (0.0, length.max(CLOSEST));
        self.outlining = self.files().map(|files| work::outlines(files, (length * DETAIL).ceil() as usize));
    }

    fn length(&self) -> f64 {
        self.current().map_or(0.0, |t| t.seconds())
    }

    pub fn sound(&self) -> Option<Sound> {
        Some(Sound::new(self.show()?, self.episode()?, self.current()?))
    }

    /// For naming and removing markers. Call [`Self::touch`] after a change.
    pub fn markers_mut(&mut self) -> Option<&mut Vec<Marker>> {
        let number = self.take;
        let takes = &mut self.episodes.get_mut(self.episode?)?.info.takes;
        takes.iter_mut().find(|t| Some(t.number) == number).map(|t| &mut t.markers)
    }

    // Cutting

    /// Changes how the take sounds, and remembers how it was. `what` is the control: while one is
    /// dragged, that is a single step to undo.
    pub fn change(&mut self, what: &str, change: impl FnOnce(&mut Take) -> bool) {
        if self.recording() {
            return;
        }
        let number = self.take;
        let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
        let Some(take) = episode.info.takes.iter_mut().find(|t| Some(t.number) == number) else { return };
        let before = take.clone();
        let films = before.angles().to_vec();
        if !change(take) {
            self.tell("Nothing of the take would remain.", true);
            return;
        }
        if *take == before {
            return;
        }
        let heard = take.angles() == films;
        let now = Instant::now();
        let same = self.last_change.as_ref().is_some_and(|(w, at)| w == what && now - *at < Duration::from_secs(1));
        if !same || what.is_empty() {
            self.undo.push(before);
        }
        self.last_change = Some((what.to_owned(), now));
        self.redo.clear();
        self.touch();
        // Another camera sounds the same.
        if heard {
            self.replay = Some(now);
        }
    }

    /// Looks at the films where the white line is. Only in Edit, and not before their files are complete.
    fn watch(&mut self) {
        if self.room != Room::Edit || self.recording() || self.cameras.filming() {
            self.screens.clear();
            return;
        }
        if self.screens.is_empty()
            && let (Some(episode), Some(take)) = (self.episode(), self.current())
            && !take.films.is_empty()
        {
            self.screens = screens::open(&episode.folder, take);
        }
        self.screens.iter().for_each(|s| s.go(self.at));
    }

    /// Shows another camera from the white line on.
    pub fn look_at(&mut self, camera: &str) {
        let at = self.at;
        self.change("", |t| {
            t.look_at(at, camera);
            true
        });
    }

    /// Whose names are in the video at the white line, and in which of the pictures.
    pub fn names(&self) -> Vec<(String, (usize, usize))> {
        let (Some(show), Some(take), Some(sound)) = (self.show(), self.current(), self.sound()) else { return Vec::new() };
        if !take.pieces().iter().any(|(a, b)| (*a..*b).contains(&self.at)) {
            return Vec::new();
        }
        let at = sound.lead() + after_cuts(&sound.pieces, self.at);
        let now = work::names(show, take, &sound).into_iter().filter(|c| (c.from..c.to).contains(&at));
        now.map(|c| (show.info.person(&c.name).0, c.place)).collect()
    }

    /// Lets the cameras follow who talks.
    pub fn follow_voices(&mut self) {
        let outlines = std::mem::take(&mut self.outlines);
        let mut found = false;
        self.change("", |t| {
            found = t.follow_voices(&outlines, DETAIL);
            true
        });
        self.outlines = outlines;
        if !found {
            self.tell("Give each camera the same name as the microphone of the person it shows. Two people need both.", true);
        }
    }

    pub fn cut(&mut self) {
        if let Some(part) = self.selection {
            self.leave_out(part);
        }
    }

    /// Cuts everything before the place being heard, or everything after it.
    pub fn trim(&mut self, start: bool) {
        self.leave_out(if start { (0.0, self.at) } else { (self.at, self.length()) });
    }

    fn leave_out(&mut self, part: Span) {
        self.change("", |t| t.cut(part));
        self.selection = None;
    }

    /// Whether something in the selection was cut.
    pub fn can_restore(&self) -> bool {
        let (Some((from, to)), Some(take)) = (self.selection, self.current()) else { return false };
        take.cuts().iter().any(|(a, b)| *a < to && *b > from)
    }

    pub fn restore(&mut self) {
        let Some(part) = self.selection.take() else { return };
        self.change("", |t| {
            t.restore(part);
            true
        });
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() && !self.recording()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty() && !self.recording()
    }

    pub fn undo(&mut self) {
        if self.can_undo()
            && let Some(old) = self.undo.pop()
            && let Some(now) = self.swap(old)
        {
            self.redo.push(now);
        }
    }

    pub fn redo(&mut self) {
        if self.can_redo()
            && let Some(old) = self.redo.pop()
            && let Some(now) = self.swap(old)
        {
            self.undo.push(now);
        }
    }

    /// Markers stay as they are: they have buttons of their own.
    fn swap(&mut self, old: Take) -> Option<Take> {
        let number = self.take;
        let take = self.episodes.get_mut(self.episode?)?.info.takes.iter_mut().find(|t| Some(t.number) == number)?;
        let mut now = std::mem::replace(take, old);
        std::mem::swap(&mut take.markers, &mut now.markers);
        (self.selection, self.last_change) = (None, None);
        self.touch();
        self.replay = Some(Instant::now());
        Some(now)
    }

    /// Begins or ends the selection at the place being heard.
    pub fn mark(&mut self, start: bool) {
        let (from, to) = self.selection.unwrap_or((0.0, self.length()));
        let part = if start { (self.at, to.max(self.at)) } else { (from.min(self.at), self.at) };
        self.selection = (part.1 > part.0).then_some(part);
    }

    /// Shows a shorter part from 0 up to 1, or a longer one above it. `around` stays in its place.
    pub fn zoom(&mut self, factor: f64, around: f64) {
        let (from, to) = self.view;
        let length = self.length().max(CLOSEST);
        let wide = ((to - from) * factor).clamp(CLOSEST, length);
        let part = ((around - from) / (to - from)).clamp(0.0, 1.0);
        self.look(around - wide * part, wide);
    }

    pub fn look(&mut self, from: f64, wide: f64) {
        let from = from.clamp(0.0, (self.length().max(CLOSEST) - wide).max(0.0));
        self.view = (from, from + wide);
    }

    pub fn step(&mut self, seconds: f64) {
        self.go_to((self.at + seconds).clamp(0.0, self.length()));
        self.follow();
    }

    /// Keeps the place being heard in the window.
    fn follow(&mut self) {
        let (from, to) = self.view;
        if self.at < from || self.at > to {
            self.look(self.at - (to - from) * 0.05, to - from);
        }
    }

    pub fn current(&self) -> Option<&Take> {
        self.episode()?.info.takes.iter().find(|t| Some(t.number) == self.take)
    }

    fn files(&self) -> Option<Vec<PathBuf>> {
        Some(self.episode()?.paths(self.current()?))
    }

    pub fn playing(&self) -> bool {
        self.player.is_some()
    }

    pub fn play_or_pause(&mut self) {
        if self.player.take().is_some() || self.recording() {
            return;
        }
        let Some(sound) = self.sound() else { return };
        let end = sound.pieces.iter().map(|(a, b)| b - a).sum::<f64>();
        if after_cuts(&sound.pieces, self.at) >= end - 0.05 {
            self.at = 0.0;
        }
        self.player = self.attempt(Player::start(&sound, self.at, self.output().as_deref()));
    }

    pub fn go_to(&mut self, seconds: f64) {
        self.at = seconds;
        if self.player.take().is_some() {
            self.play_or_pause();
        }
    }

    // Finishing and publishing

    /// There is an MP3 of what the editor shows.
    pub fn has_export(&self) -> bool {
        let (Some(show), Some(episode), Some(take)) = (self.show(), self.episode(), self.current()) else { return false };
        self.finishing.is_none() && episode.is_made_from(&show.info, take)
    }

    /// There is one, but something was changed since.
    pub fn outdated(&self) -> bool {
        !self.has_export() && self.episode().is_some_and(|e| e.export().is_file())
    }

    /// There is a video of what the editor shows.
    pub fn has_movie(&self, format: Format) -> bool {
        let (Some(show), Some(episode), Some(take)) = (self.show(), self.episode(), self.current()) else { return false };
        self.shooting.is_none() && episode.is_filmed_from(&show.info, take, format)
    }

    /// Publishing includes the video.
    pub fn sends_video(&self) -> bool {
        let wanted = self.show().is_some_and(|s| !s.info.audio_only);
        wanted && podbooth_camera::WORKS && self.current().is_some_and(|t| !t.films.is_empty())
    }

    pub fn make_movie(&mut self, format: Format) {
        let (Some(show), Some(episode), Some(take)) = (self.show(), self.episode(), self.current()) else { return };
        if !self.busy() && !take.films.is_empty() {
            let made = Made { take: take.number, seconds: 0.0, recipe: episode.movie_recipe(&show.info, take, format) };
            let job = work::film(show.clone(), episode.clone(), take.clone(), format);
            self.shooting = Some((job, made, format));
            if format == Format::Full {
                self.movie = None;
            }
        }
    }

    pub fn make_mp3(&mut self) {
        let (Some(show), Some(episode), Some(take)) = (self.show(), self.episode(), self.current()) else { return };
        if !self.busy() {
            let made = Made { take: take.number, seconds: 0.0, recipe: episode.recipe(&show.info, take) };
            self.finishing = Some(work::finish(show.clone(), episode.clone(), take.clone()));
            self.making = Some(made);
        }
    }

    pub fn publish(&mut self, accepted: Option<String>) {
        let Some(recipes) = self.recipes().filter(|_| !self.busy()) else { return };
        self.touch();
        self.flush();
        (self.question, self.public) = (None, None);
        let checked = self.server.check();
        if self.attempt(checked).is_none() {
            return;
        }
        if self.secret.0.is_empty() {
            self.secret = self.server.saved_secret().unwrap_or_default();
        }
        self.plan = Some(Plan { recipes, accepted, welcome: false });
        self.go_on();
    }

    /// Of what publishing would send now.
    fn recipes(&self) -> Option<(String, Option<String>)> {
        let (show, episode, take) = (&self.show()?.info, self.episode()?, self.current()?);
        Some((episode.recipe(show, take), self.sends_video().then(|| episode.movie_recipe(show, take, Format::Web))))
    }

    /// The next step of publishing.
    fn go_on(&mut self) {
        let Some(plan) = &self.plan else { return };
        if self.recipes().as_ref() != Some(&plan.recipes) {
            self.plan = None;
            self.tell("Something was changed in the meantime, so nothing was sent. Publish again when you are done.", true);
            return;
        }
        let trust = Trust { known_hosts: self.folder.join("known_hosts"), accepted: plan.accepted.clone() };
        let (server, secret) = (self.server.clone(), self.secret.clone());
        let video = plan.recipes.1.is_some();
        let (sound_there, video_there) = (self.has_export(), !video || self.has_movie(Format::Web));
        if !(sound_there && video_there || plan.welcome) {
            self.sending = Some(work::knock(server, secret, trust));
            return;
        }
        if !sound_there {
            return self.make_mp3();
        }
        if !video_there {
            return self.make_movie(Format::Web);
        }
        let (Some(show), Some(episode)) = (self.show().cloned(), self.episode().cloned()) else { return };
        let seconds = episode.info.made.as_ref().map_or(0.0, |m| m.seconds);
        self.sending = Some(work::publish(Shipment { show, episode, seconds, video, server, secret, trust }));
    }

    fn sent(&mut self, sent: Sent) {
        if let (Sent::Welcome, Some(plan)) = (&sent, &mut self.plan) {
            plan.welcome = true;
            return;
        }
        self.plan = None;
        match sent {
            Sent::Welcome => {}
            Sent::Unknown { fingerprint } => self.question = Some(fingerprint),
            Sent::Failed(e) => self.tell(e, true),
            Sent::Done(done, public) => {
                let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
                let what = if done.video.is_some() { "the episode, its video and the feed" } else { "the episode and the feed" };
                episode.info.published = Some(done);
                let result = episode.save();
                if self.attempt(result).is_none() {
                    return;
                }
                self.public = Some(public);
                // Only a password that worked is worth keeping.
                let kept = if self.secret.0.is_empty() { Ok(()) } else { self.server.save_secret(&self.secret) };
                if self.attempt(kept).is_some() {
                    self.tell(format!("Published. The server confirmed {what}."), false);
                }
            }
        }
    }

    // Every frame

    pub fn update(&mut self, seconds: f32) {
        if let Some(news) = self.prefs.work() {
            self.tell(news, false);
        }
        if self.room == Room::Record || self.prefs.page() == Some(Page::Sound) {
            let devices = self.devices.get_or_insert_with(watch_inputs);
            if let Some(list) = devices.try_iter().last() {
                match list {
                    Ok(list) => self.inputs = list,
                    Err(e) => self.tell(format!("{e:#}"), true),
                }
            }
        } else {
            self.devices = None;
        }
        self.listen(seconds);
        self.work_together();
        self.film();
        self.hear();
        self.work_live();
        self.work_ai();
        self.sounds();
        if let Some(done) = self.importing.as_ref().and_then(Job::poll) {
            self.importing = None;
            if let Some((folder, clips)) = self.attempt(done.map_err(anyhow::Error::msg)) {
                self.imported(&folder, clips);
            }
        }
        if self.record_for.is_some()
            && matches!(self.recorder, Recorder::Ready(_))
            && self.everyone_is_ready()
            && self.obstacle().is_none()
        {
            self.toggle_recording();
            self.record_for = None;
        }
        if let Some(player) = &self.player {
            self.at = player.position().min(self.current().map_or(0.0, |t| t.seconds()));
            self.played = player.peak().max(self.played * 0.9);
            if player.ended() {
                self.player = None;
            }
            self.follow();
        }
        // Not while a control still moves, as each start takes a moment.
        if self.replay.is_some_and(|r| r.elapsed() > Duration::from_millis(250)) {
            self.replay = None;
            self.go_to(self.at);
        }
        self.watch();
        if let Some(done) = self.outlining.as_ref().and_then(Job::poll) {
            self.outlining = None;
            self.outlines = done.unwrap_or_default();
        }
        if let Some(done) = self.shooting.as_ref().and_then(|(job, ..)| job.poll()) {
            let made = self.shooting.take().map(|(_, made, format)| (made, format));
            let movie = self.attempt(done.map_err(anyhow::Error::msg).and_then(|r| r));
            let mut good = false;
            if let (Some(movie), Some((made, format))) = (movie, made) {
                if let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) {
                    let made = Some(Made { seconds: movie.seconds, ..made });
                    match format {
                        Format::Full => episode.info.movie = made,
                        Format::Web => episode.info.web = made,
                    }
                    let result = episode.save();
                    good = self.attempt(result).is_some();
                }
                if format == Format::Full {
                    self.movie = Some(movie);
                }
            }
            self.plan.take_if(|_| !good);
        }
        if let Some(done) = self.finishing.as_ref().and_then(Job::poll) {
            self.finishing = None;
            let done = done.map_err(anyhow::Error::msg).and_then(|r| r);
            let made = self.making.take();
            let mut good = false;
            if let Some(finished) = self.attempt(done) {
                if let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) {
                    episode.info.made = made.map(|m| Made { seconds: finished.seconds, ..m });
                    let result = episode.save();
                    good = self.attempt(result).is_some();
                }
                self.finished = Some(finished);
            }
            self.plan.take_if(|_| !good);
        }
        if let Some(done) = self.painting.as_ref().and_then(Job::poll) {
            (self.painting, self.new_cover) = (None, false);
            self.painted(done.map_err(anyhow::Error::msg).and_then(|r| r));
        }
        if let Some(done) = self.sending.as_ref().and_then(Job::poll) {
            self.sending = None;
            match done {
                Ok(sent) => self.sent(sent),
                Err(e) => {
                    self.plan = None;
                    self.tell(e, true);
                }
            }
        }
        if self.plan.is_some() && !self.busy() {
            self.go_on();
        }
        if self.settings != self.saved {
            self.touch();
        }
        if self.changed.is_some_and(|c| c.elapsed() > Duration::from_secs(1)) {
            self.flush();
        }
        let old =
            |n: &mut News| n.since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(if n.bad { 20 } else { 6 });
        if self.news.as_mut().is_some_and(old) {
            self.news = None;
        }
    }

    /// Something moves that has to be drawn.
    pub fn alive(&self) -> bool {
        self.input.is_some()
            || self.player.is_some()
            || self.finishing.is_some()
            || self.shooting.is_some()
            || self.sending.is_some()
            || self.outlining.is_some()
            || self.screens.iter().any(|s| s.waits(self.at))
            || self.painting.is_some()
            || self.importing.is_some()
            || !self.shots.is_empty()
            || self.wizard.is_some()
            || self.prefs.waits()
            || self.cohost.waits()
            || self.arrives()
            || self.prompter.running()
            || self.live.on()
    }

    /// Loudness for the booth, 0 to 1.
    pub fn voice(&self) -> f32 {
        let loudest = self.levels.iter().fold(0.0f32, |m, l| m.max(l.now));
        crate::parts::scale(if self.playing() { self.played } else { loudest })
    }

    /// Finishes a running take before the program ends.
    pub fn close(&mut self) {
        self.silence();
        if let (true, Some(input)) = (self.recording(), &self.input) {
            input.stop();
            let deadline = Instant::now() + Duration::from_secs(4);
            while (self.recording() || self.cameras.filming()) && Instant::now() < deadline {
                self.listen(0.0);
                self.film();
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.input = None;
        self.cameras.eyes.clear();
        self.touch();
        self.flush();
    }
}
