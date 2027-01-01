// SPDX-License-Identifier: GPL-3.0-or-later
//! Teleprompters: the script rolls by itself on other screens, in windows, on TVs and in browsers, one for each person.
//! All of them compute their place from the same clock, so nothing has to be sent while they roll.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use eframe::egui::{
    Align2, Color32, Context, FontId, Key, Mesh, Painter, Rect, Shape, Stroke, StrokeKind, Ui, ViewportBuilder, ViewportId,
    epaint, pos2, vec2,
};
use serde::{Deserialize, Serialize};

use crate::parts;
use crate::rundown;
use crate::theme::{self, BLUE, GOLD, GREEN, RED, RED_TEXT};
use crate::web::Server;

/// Parts of the width: the empty edge on both sides, and the height of a line for letters of size 1.
pub const EDGE: f32 = 0.06;
pub const LEADING: f32 = 1.3;
/// Brightness of what somebody else reads. Still easy to follow.
pub const OTHER: u8 = 135;
/// How far down the line is that one reads.
pub const READING: f32 = 0.36;

/// Stand for what isn't a monitor, among the names of screens.
pub const WEB: &str = "Phone, tablet or browser";
pub const WINDOW: &str = "In a window";
/// Before the key of another PodBooth, which shows the script there.
pub const BOOTH: &str = "booth:";
/// More people than anyone seats, and few enough for one computer to draw.
pub const MOST: usize = 8;
/// Seconds that a cue stays.
const CUE: f32 = 8.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Words in a minute.
    pub speed: f32,
    /// Starts and stops with the recording.
    pub along: bool,
    pub people: Vec<Person>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { speed: 130.0, along: true, people: vec![Person { screen: WINDOW.into(), ..Person::new(1) }] }
    }
}

/// Someone who reads, with a teleprompter of their own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    /// Stays the same when others leave. Their own scripts are kept under it.
    pub id: u32,
    pub name: String,
    /// Name of the screen. Empty: none yet.
    pub screen: String,
    /// Size of the letters, in percent of the width of the screen.
    pub size: f32,
    /// For a pane of glass in front of the camera.
    pub mirror: bool,
}

impl Default for Person {
    fn default() -> Self {
        Self::new(1)
    }
}

impl Person {
    /// Which PodBooth they sit at, if it is another one.
    pub fn booth(&self) -> Option<&str> {
        self.screen.strip_prefix(BOOTH)
    }

    fn new(id: u32) -> Self {
        Self { id, name: format!("Person {id}"), screen: String::new(), size: 5.5, mirror: false }
    }
}

impl Settings {
    /// Puts right what a file may hold: nobody at all, too many, or two with the same number.
    pub fn tidy(&mut self) {
        self.people.truncate(MOST);
        if self.people.is_empty() {
            self.people = Self::default().people;
        }
        for i in 1..self.people.len() {
            if self.people[..i].iter().any(|p| p.id == self.people[i].id) {
                self.people[i].id = self.free_id();
            }
        }
    }

    fn free_id(&self) -> u32 {
        (1..).find(|id| self.people.iter().all(|p| p.id != *id)).unwrap_or_default()
    }

    /// Returns their place in the list.
    pub fn add(&mut self) -> Option<usize> {
        if self.people.len() >= MOST {
            return None;
        }
        self.people.push(Person::new(self.free_id()));
        Some(self.people.len() - 1)
    }

    /// Gives someone a screen. A monitor shows one script, so whoever had it loses it.
    pub fn seat(&mut self, who: usize, screen: &str) {
        for (i, person) in self.people.iter_mut().enumerate() {
            if i == who {
                screen.clone_into(&mut person.screen);
            } else if person.screen == screen && screen != WEB && screen != WINDOW {
                person.screen.clear();
            }
        }
    }
}

/// Where the script is, in lines from its start.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scroll {
    at: f64,
    since: Option<Instant>,
    /// Lines in a second.
    rate: f64,
    end: f64,
}

impl Scroll {
    pub fn now(&self) -> f64 {
        let moved = self.since.map_or(0.0, |s| s.elapsed().as_secs_f64() * self.rate);
        (self.at + moved).clamp(0.0, self.end)
    }

    pub fn running(&self) -> bool {
        self.since.is_some() && self.now() < self.end
    }

    /// Until the last line, in seconds.
    pub fn left(&self) -> f64 {
        if self.rate > 0.0 { (self.end - self.now()) / self.rate } else { 0.0 }
    }

    fn set(&mut self, at: f64, run: bool) {
        self.at = at.clamp(0.0, self.end);
        self.since = run.then(Instant::now);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub words: String,
    /// Someone else reads it.
    pub other: bool,
    /// It came in while the show runs.
    pub news: bool,
    /// Which paragraph of the script it is from.
    pub paragraph: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tally {
    #[default]
    Off,
    On,
    Next,
}

impl Tally {
    /// Whether the microphone is recorded is another matter, so this doesn't say "on air".
    pub fn word(self) -> Option<(&'static str, Color32)> {
        match self {
            Self::Off => None,
            Self::On => Some(("YOU ARE ON", RED)),
            Self::Next => Some(("YOU ARE NEXT", GREEN)),
        }
    }
}

/// Where the show is, for one person.
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub tally: Tally,
    pub segment: String,
    /// When the segment should end.
    pub until: Instant,
}

impl Light {
    /// Seconds, below 0 when it is over.
    pub fn left(&self) -> f64 {
        let now = Instant::now();
        self.until.saturating_duration_since(now).as_secs_f64() - now.saturating_duration_since(self.until).as_secs_f64()
    }

    /// The same but for small corrections of the clock.
    fn agrees(&self, other: &Self) -> bool {
        let apart = (self.left() - other.left()).abs();
        self.tally == other.tally && self.segment == other.segment && apart < 0.3
    }
}

/// What the screen of one person shows.
#[derive(Debug, Clone, Default)]
pub struct Board {
    pub lines: Arc<Vec<Line>>,
    pub scroll: Scroll,
    pub size: f32,
    pub mirror: bool,
    pub on_air: bool,
    /// Rises with every change.
    pub version: u64,
    /// A few large words from the producer.
    pub cue: Option<String>,
    pub light: Option<Light>,
    /// Name of the person, while the test picture is on it.
    pub test: Option<String>,
}

impl Board {
    #[cfg(test)]
    pub fn load(&mut self, lines: Vec<Line>, rate: f64) {
        self.scroll.end = lines.len().saturating_sub(1) as f64;
        self.scroll.rate = rate;
        self.lines = Arc::new(lines);
        self.version += 1;
    }

    pub fn move_to(&mut self, line: f64, run: bool) {
        self.scroll.set(line, run);
        self.version += 1;
    }

    fn set_cue(&mut self, cue: Option<String>) {
        if self.cue != cue {
            self.cue = cue;
            self.version += 1;
        }
    }

    fn set_light(&mut self, light: Option<&Light>) {
        let same = match (&self.light, light) {
            (Some(old), Some(new)) => old.agrees(new),
            (old, new) => old.is_none() && new.is_none(),
        };
        if !same {
            self.light = light.cloned();
            self.version += 1;
        }
    }

    fn set_test(&mut self, test: Option<String>) {
        if self.test != test {
            self.test = test;
            self.version += 1;
        }
    }
}

/// What a key asks for, on whichever screen it was pressed. It counts for everyone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wish {
    Turn,
    Step(f64),
    Start,
    /// The window of the person with this number was closed.
    Close(u32),
}

/// The same keys on every screen. Page keys are what remote controls for slides send.
fn wishes(ctx: &Context) -> Vec<Wish> {
    let keys = [
        (Key::Space, Wish::Turn),
        (Key::ArrowUp, Wish::Step(-1.0)),
        (Key::ArrowDown, Wish::Step(1.0)),
        (Key::PageUp, Wish::Step(-4.0)),
        (Key::PageDown, Wish::Step(4.0)),
        (Key::Home, Wish::Start),
    ];
    ctx.input(|i| keys.into_iter().filter(|(key, _)| i.key_pressed(*key)).map(|(_, wish)| wish).collect())
}

pub type Shared = Arc<Mutex<Board>>;
type Photo = Box<dyn FnOnce(&Context) + Send>;

pub fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A monitor, or a TV that the system uses as one.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub index: usize,
    pub name: String,
    pub pixels: (u32, u32),
    /// Where it is among the others, in points of the system.
    pub place: Rect,
    /// PodBooth's own window is on it.
    pub here: bool,
}

/// The running side of a person's teleprompter.
#[derive(Default)]
pub struct Seat {
    id: u32,
    pub board: Shared,
    /// Its window was closed. The others go on.
    pub closed: bool,
    /// For other devices, while they are what is chosen.
    pub web: Option<Result<Server, String>>,
    made_of: Option<(Reading, f32, f32)>,
}

/// What someone reads, and whose names in it mean that somebody else does.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub script: String,
    pub me: String,
    pub all: Vec<String>,
}

#[derive(Default)]
pub struct Prompter {
    pub on: bool,
    /// In the order of the people in the settings.
    pub seats: Vec<Seat>,
    pub screens: Vec<Screen>,
    /// Every screen tells whose it is.
    pub names: bool,
    /// Only the screen of the person with this number, which is being connected.
    pub trying: Option<u32>,
    /// For the person with this number, and since when.
    cues: BTreeMap<u32, (String, Instant)>,
    /// By the number of the person, while the rundown runs.
    pub lights: BTreeMap<u32, Light>,
    /// Who gets the next one. `None`: everyone.
    pub cue_to: Option<u32>,
    pub cue_text: String,
    looked: Option<Instant>,
    wishes: Arc<Mutex<Vec<Wish>>>,
    /// Takes a picture of the first one, once.
    pub photo: Arc<Mutex<Option<Photo>>>,
}

impl Prompter {
    /// Asks the system for its screens, once a second.
    pub fn look(&mut self, window: Option<&winit::window::Window>) {
        if self.looked.is_some_and(|l| l.elapsed().as_secs_f32() < 1.0) {
            return;
        }
        self.looked = Some(Instant::now());
        if let Some(window) = window {
            self.screens = screens(window);
        }
    }

    pub fn chosen(&self, person: &Person) -> Option<&Screen> {
        self.screens.iter().find(|s| s.name == person.screen)
    }

    /// The first one that shows something sets the time for all.
    fn leader(&self) -> Option<Scroll> {
        self.seats.iter().map(|s| lock(&s.board).scroll).find(|s| s.end > 0.0)
    }

    pub fn running(&self) -> bool {
        self.on && self.seats.iter().any(|s| lock(&s.board).scroll.running())
    }

    /// Until everyone is through, in seconds.
    pub fn left(&self) -> f64 {
        self.seats.iter().map(|s| lock(&s.board).scroll.left()).fold(0.0, f64::max)
    }

    pub fn play(&self, run: bool) {
        // At the end it begins again.
        let again = run && self.left() <= 0.0;
        for seat in &self.seats {
            let mut board = lock(&seat.board);
            let at = if again { 0.0 } else { board.scroll.now() };
            board.move_to(at, run);
        }
    }

    /// Large on the screen of the one who was chosen, or of everyone.
    pub fn cue(&mut self, settings: &Settings, text: &str) {
        for person in settings.people.iter().filter(|p| self.cue_to.is_none_or(|id| id == p.id)) {
            self.cues.insert(person.id, (text.to_owned(), Instant::now()));
        }
    }

    /// From the hostmaster, for as long as they show it.
    pub fn take_cue(&mut self, person: u32, text: Option<&str>) {
        match text {
            Some(text) => drop(self.cues.insert(person, (text.to_owned(), Instant::now()))),
            None => drop(self.cues.remove(&person)),
        }
    }

    pub fn cue_for(&self, person: u32) -> Option<&str> {
        self.cues.get(&person).filter(|(_, since)| since.elapsed().as_secs_f32() < CUE).map(|(text, _)| text.as_str())
    }

    /// Where somebody is in their script, in seconds, and whether it rolls.
    pub fn clock(&self, who: usize) -> Option<(f64, bool)> {
        let scroll = lock(&self.seats.get(who)?.board).scroll;
        let at = if scroll.rate > 0.0 { scroll.now() / scroll.rate } else { 0.0 };
        Some((at, scroll.running()))
    }

    /// Which paragraph somebody reads now. `None` if they haven't begun.
    pub fn paragraph(&self, who: usize) -> Option<usize> {
        let board = lock(&self.seats.get(who)?.board);
        let at = board.scroll.now();
        let begun = at > 0.0 || board.scroll.running();
        board.lines.get(at.round() as usize).filter(|_| begun).map(|l| l.paragraph)
    }

    /// Goes where the clock of the hostmaster is, if it isn't there already.
    pub fn follow(&self, seconds: f64, run: bool) {
        for seat in &self.seats {
            let mut board = lock(&seat.board);
            let scroll = board.scroll;
            let at = (seconds * scroll.rate).clamp(0.0, scroll.end);
            if scroll.since.is_some() != run || (scroll.now() - at).abs() > scroll.rate * 0.1 {
                board.move_to(at, run);
            }
        }
    }

    /// Moves everyone by the time that so many lines take the first one.
    pub fn step(&self, lines: f64) {
        let Some(first) = self.leader().filter(|f| f.rate > 0.0) else { return };
        let seconds = ((first.now() + lines).round().clamp(0.0, first.end) - first.now()) / first.rate;
        for seat in &self.seats {
            let mut board = lock(&seat.board);
            let (at, run) = (board.scroll.now() + seconds * board.scroll.rate, board.scroll.since.is_some());
            board.move_to(at, run);
        }
    }

    pub fn keys(&self, ctx: &Context) {
        lock(&self.wishes).extend(wishes(ctx));
    }

    /// Brings the scripts and the settings to the screens.
    pub fn update(&mut self, ctx: &Context, settings: &Settings, readings: Vec<Reading>, on_air: bool) {
        if !self.on {
            self.seats.clear();
            self.names = false;
            lock(&self.wishes).clear();
            return;
        }
        // People come and go; whoever stays keeps their place.
        let mut old = std::mem::take(&mut self.seats);
        for person in &settings.people {
            let at = old.iter().position(|s| s.id == person.id);
            self.seats.push(at.map(|i| old.swap_remove(i)).unwrap_or_else(|| Seat { id: person.id, ..Seat::default() }));
        }
        let asked = std::mem::take(&mut *lock(&self.wishes));
        for wish in asked {
            match wish {
                Wish::Turn => self.play(!self.running()),
                Wish::Step(lines) => self.step(lines),
                Wish::Start => self.seats.iter().for_each(|s| lock(&s.board).move_to(0.0, false)),
                Wish::Close(id) => self.seats.iter_mut().filter(|s| s.id == id).for_each(|s| s.closed = true),
            }
        }
        if self.seats.iter().zip(&settings.people).all(|(s, p)| s.closed || p.screen.is_empty())
            && self.seats.iter().any(|s| s.closed)
        {
            self.on = false;
            self.seats.clear();
            return;
        }
        let leader = self.leader();
        for ((seat, person), reading) in self.seats.iter_mut().zip(&settings.people).zip(readings) {
            if person.screen != WEB {
                seat.web = None;
            } else if seat.web.is_none() {
                seat.web = Some(Server::start(seat.board.clone()).map_err(|e| format!("{e:#}")));
            }
            let mut board = lock(&seat.board);
            let test = if self.names { true } else { self.trying == Some(person.id) };
            board.set_test(test.then(|| person.name.clone()));
            let cue = self.cues.get(&person.id).filter(|(_, since)| since.elapsed().as_secs_f32() < CUE);
            board.set_cue(cue.map(|(text, _)| text.clone()));
            board.set_light(self.lights.get(&person.id));
            let before = (board.on_air, board.mirror);
            (board.on_air, board.mirror) = (on_air, person.mirror);
            if before != (board.on_air, board.mirror) {
                board.version += 1;
            }
            let now = (reading, person.size, settings.speed);
            if seat.made_of.as_ref() == Some(&now) {
                continue;
            }
            let (reading, size, speed) = &now;
            // Where it was in the text; who joins later goes to where the others are.
            let (mut part, mut run) = (board.scroll.now() / board.scroll.end.max(1.0), board.scroll.since.is_some());
            let joins = seat.made_of.is_none();
            let (line, mut same) = (board.scroll.now(), 0);
            if seat.made_of.as_ref().is_none_or(|(r, s, _)| r != reading || s != size) {
                let new = wrap(ctx, reading, *size);
                same = board.lines.iter().zip(&new).take_while(|(a, b)| a.words == b.words).count();
                board.lines = Arc::new(new);
            }
            let words = reading.script.split_whitespace().count().max(1) as f64;
            board.scroll.end = board.lines.len().saturating_sub(1) as f64;
            board.scroll.rate = f64::from(*speed) / 60.0 * board.scroll.end / words;
            if joins && let Some(first) = leader.filter(|f| f.rate > 0.0) {
                let seconds = first.now() / first.rate;
                part = seconds * board.scroll.rate / board.scroll.end.max(1.0);
                run = first.since.is_some();
            }
            // What changed further down must not move what is being read.
            let at = if !joins && line < same as f64 { line } else { part * board.scroll.end };
            board.size = *size;
            board.move_to(at, run);
            seat.made_of = Some(now);
        }
    }

    /// Opens the windows, or fills the chosen screens. Has to be called for every picture of the main window.
    pub fn show(&self, ctx: &Context, settings: &Settings) {
        if !self.on || ctx.embed_viewports() {
            return;
        }
        #[cfg(target_os = "macos")]
        cover_menu_bar(
            &settings.people.iter().filter(|p| self.chosen(p).is_some_and(|s| !s.here)).map(title).collect::<Vec<_>>(),
        );
        for (seat, person) in self.seats.iter().zip(&settings.people).filter(|(s, _)| !s.closed) {
            let look = ViewportBuilder::default().with_title(title(person)).with_active(false);
            let look = match self.chosen(person) {
                // The Mac may keep its menu bar above whatever fills a screen, so there we cover the screen ourselves.
                Some(screen) if cfg!(target_os = "macos") && !screen.here => {
                    let zoom = ctx.zoom_factor();
                    let (at, size) = (screen.place.min / zoom, screen.place.size() / zoom);
                    look.with_position(at)
                        .with_inner_size(size)
                        .with_decorations(false)
                        .with_has_shadow(false)
                        .with_resizable(false)
                }
                Some(screen) => look.with_monitor(screen.index).with_decorations(false),
                None if person.screen == WINDOW => look.with_inner_size([960.0, 540.0]),
                // It opens as soon as the screen is there.
                None => continue,
            };
            let (board, photo, wished, number) = (seat.board.clone(), self.photo.clone(), self.wishes.clone(), seat.id);
            let id = ViewportId::from_hash_of(("prompter", seat.id, &person.screen));
            ctx.show_viewport_deferred(id, look, move |ui, _| {
                let ctx = ui.ctx().clone();
                let mut asked = wishes(&ctx);
                if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
                    asked.push(Wish::Close(number));
                }
                if !asked.is_empty() {
                    lock(&wished).extend(asked);
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                let copy = lock(&board).clone();
                paint(ui, ui.max_rect(), &copy);
                if let Some(take) = lock(&photo).take() {
                    take(&ctx);
                }
                if copy.scroll.running() {
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            });
        }
    }
}

fn title(person: &Person) -> String {
    format!("Teleprompter: {}", person.name)
}

/// Whose turn a paragraph begins, as in "Person 2: Good evening". "Everyone:" gives it back to all.
fn speaker<'a>(paragraph: &str, all: &'a [String]) -> Option<Option<&'a str>> {
    let name = paragraph.split_once(':')?.0.trim();
    if ["everyone", "all"].iter().any(|w| name.eq_ignore_ascii_case(w)) {
        return Some(None);
    }
    all.iter().find(|n| n.trim().to_lowercase() == name.to_lowercase() && !name.is_empty()).map(|n| Some(n.as_str()))
}

/// Who reads news, as in "BREAKING, Alex: It rains". `Some(None)`: everyone. Whose turn it was stays as it was.
fn breaking<'a>(paragraph: &str, all: &'a [String]) -> Option<Option<&'a str>> {
    let who = paragraph.strip_prefix("BREAKING")?.split_once(':')?.0;
    let Some(who) = who.strip_prefix(',') else { return who.trim().is_empty().then_some(None) };
    all.iter().find(|n| n.trim().to_lowercase() == who.trim().to_lowercase()).map(|n| Some(n.as_str()))
}

/// Breaks the script into the lines that every screen of this person shows, whatever its shape.
fn wrap(ctx: &Context, reading: &Reading, size: f32) -> Vec<Line> {
    const LETTERS: f32 = 20.0;
    let width = (1.0 - 2.0 * EDGE) / (size / 100.0) * LETTERS;
    let mut turn = None;
    let mut lines = Vec::new();
    for (number, paragraph) in reading.script.trim().lines().enumerate() {
        let news = breaking(paragraph, &reading.all);
        if news.is_none() {
            turn = speaker(paragraph, &reading.all).unwrap_or(turn);
        }
        let other = news.unwrap_or(turn).is_some_and(|t| t != reading.me);
        let galley = ctx.fonts_mut(|f| f.layout(paragraph.to_owned(), theme::heavy(LETTERS), Color32::WHITE, width));
        lines.extend(galley.rows.iter().map(|row| {
            let words = row.glyphs.iter().map(|g| g.chr).collect::<String>().trim().to_owned();
            Line { words, other, news: news.is_some(), paragraph: number }
        }));
    }
    lines
}

/// Above the menu bar and the Dock, on the screens that are only for reading.
#[cfg(target_os = "macos")]
fn cover_menu_bar(titles: &[String]) {
    use objc2_app_kit::{NSApplication, NSPopUpMenuWindowLevel, NSWindowStyleMask};
    let Some(main) = objc2_foundation::MainThreadMarker::new() else { return };
    for window in NSApplication::sharedApplication(main).windows() {
        let bare = !window.styleMask().contains(NSWindowStyleMask::Titled);
        if !bare || !titles.contains(&window.title().to_string()) {
            continue;
        }
        if window.level() != NSPopUpMenuWindowLevel {
            window.setLevel(NSPopUpMenuWindowLevel);
        }
        // New windows are pushed below the menu bar, so it gets its whole screen only now.
        if let Some(whole) = window.screen().map(|s| s.frame())
            && window.frame() != whole
        {
            window.setFrame_display(whole, true);
        }
    }
}

/// The script as one sees it on every screen.
pub fn paint(ui: &Ui, area: Rect, board: &Board) {
    let ctx = ui.ctx();
    let painter = ui.painter().with_clip_rect(area);
    painter.rect_filled(area, 0, Color32::BLACK);
    let letters = area.width() * board.size / 100.0;
    if let Some(name) = &board.test {
        let line = area.width() * 0.004;
        painter.rect_stroke(area, 0, Stroke::new(line * 2.0, GOLD), StrokeKind::Inside);
        let words = |y: f32, text: &str, size: f32, color| {
            painter.text(area.center() + vec2(0.0, y), Align2::CENTER_CENTER, text, theme::heavy(size), color);
        };
        words(-letters * 1.3, "Your script will be here", letters, Color32::WHITE);
        words(0.0, "in letters of this size", letters, Color32::WHITE);
        words(letters * 1.9, name, letters * 1.1, GOLD);
        return;
    }
    let tall = letters * LEADING;
    let line = area.top() + area.height() * READING;
    let at = board.scroll.now();
    let mut shapes = Vec::new();
    ctx.fonts_mut(|fonts| {
        for (i, text) in board.lines.iter().enumerate() {
            let y = line + (i as f64 - at) as f32 * tall;
            if y < area.top() - tall || y > area.bottom() + tall || text.words.is_empty() {
                continue;
            }
            let color = match (i as f64) < at - 0.6 {
                true => Color32::from_gray(if text.other { 80 } else { 110 }),
                false if text.news => GOLD.gamma_multiply(if text.other { 0.6 } else { 1.0 }),
                false if text.other => Color32::from_gray(OTHER),
                false => Color32::WHITE,
            };
            let place = pos2(area.left() + area.width() * EDGE, y);
            shapes.push(Shape::text(fonts, place, Align2::LEFT_CENTER, &text.words, theme::heavy(letters), color));
        }
        let small = FontId::proportional((area.width() * 0.018).max(11.0));
        let corner = area.right_bottom() - vec2(area.width() * 0.02, area.width() * 0.015);
        let left = parts::time(board.scroll.left().ceil());
        shapes.push(Shape::text(fonts, corner, Align2::RIGHT_BOTTOM, left, small, Color32::from_gray(150)));
    });
    // Arrows at the line that one reads.
    let (arrow, x) = (area.width() * 0.022, area.left() + area.width() * 0.012);
    shapes.push(Shape::convex_polygon(
        vec![pos2(x, line - arrow * 0.8), pos2(x + arrow, line), pos2(x, line + arrow * 0.8)],
        GOLD,
        Stroke::NONE,
    ));
    let done = if board.scroll.end > 0.0 { (at / board.scroll.end) as f32 } else { 0.0 };
    let bar = Rect::from_min_size(area.left_bottom() - vec2(0.0, 5.0), vec2(area.width() * done, 5.0));
    shapes.push(Shape::rect_filled(bar, 0, BLUE));
    if board.on_air {
        shapes.push(Shape::circle_filled(area.right_top() + vec2(-1.0, 1.0) * area.width() * 0.025, area.width() * 0.009, RED));
    }
    if let Some(light) = &board.light {
        let (size, left) = (area.width() * 0.024, light.left());
        let color = match left {
            l if l <= 0.0 => RED_TEXT,
            l if l <= rundown::SOON => GOLD,
            _ => Color32::from_gray(190),
        };
        ctx.fonts_mut(|fonts| {
            // On black, as the script rolls below it.
            let name: String = light.segment.chars().take(40).collect();
            let text = fonts.layout_no_wrap(format!("{name}   {}", rundown::clock(left)), theme::heavy(size), color);
            let place = Rect::from_min_size(
                area.left_bottom() + vec2(area.width() * 0.02, -area.width() * 0.015 - text.size().y),
                text.size(),
            );
            shapes.push(Shape::rect_filled(place.expand(size * 0.3), 4, Color32::BLACK));
            shapes.push(Shape::galley(place.min, text, color));
            if let Some((word, color)) = light.tally.word() {
                let text = fonts.layout_no_wrap(word.to_owned(), theme::heavy(size), Color32::WHITE);
                let corner = area.right_top() + vec2(-area.width() * 0.05, area.width() * 0.0125);
                let place = Rect::from_min_size(corner - vec2(text.size().x, 0.0), text.size());
                shapes.push(Shape::rect_filled(
                    place.expand2(vec2(size * 0.5, size * 0.15)),
                    6,
                    color.lerp_to_gamma(Color32::BLACK, 0.35),
                ));
                shapes.push(Shape::galley(place.min, text, Color32::WHITE));
            }
        });
    }
    if let Some(cue) = &board.cue {
        let tall = (area.height() * 0.2).min(area.width() * 0.13);
        let band = Rect::from_min_size(area.min, vec2(area.width(), tall));
        shapes.push(Shape::rect_filled(band, 0, GOLD));
        // As large as fits.
        let size = (tall * 0.66).min(area.width() * 1.5 / cue.chars().count().max(1) as f32);
        ctx.fonts_mut(|fonts| {
            shapes.push(Shape::text(fonts, band.center(), Align2::CENTER_CENTER, cue, theme::heavy(size), theme::NAVY));
        });
    }
    if board.mirror { mirrored(ctx, &painter, area, shapes) } else { painter.extend(shapes) }
}

/// Left and right swapped, for a pane of glass. Text can only be turned around once it is triangles.
fn mirrored(ctx: &Context, painter: &Painter, area: Rect, shapes: Vec<Shape>) {
    let clipped = shapes.into_iter().map(|shape| epaint::ClippedShape::new(area, shape)).collect();
    for part in ctx.tessellate(clipped, ctx.pixels_per_point()) {
        if let epaint::Primitive::Mesh(mut mesh) = part.primitive {
            mesh.vertices.iter_mut().for_each(|v| v.pos.x = area.left() + area.right() - v.pos.x);
            painter.add(Shape::Mesh(Arc::<Mesh>::new(mesh)));
        }
    }
}

fn screens(window: &winit::window::Window) -> Vec<Screen> {
    let here = window.current_monitor();
    let mut all: Vec<Screen> = Vec::new();
    for (index, monitor) in window.available_monitors().enumerate() {
        let mut name = name(&monitor).unwrap_or_else(|| format!("Screen {}", index + 1));
        // Two of the same kind.
        let same = all.iter().filter(|s| s.name.starts_with(&name)).count();
        if same > 0 {
            name = format!("{name} ({})", same + 1);
        }
        let pixels = (monitor.size().width, monitor.size().height);
        let scale = monitor.scale_factor();
        let (at, size) = (monitor.position().to_logical::<f32>(scale), monitor.size().to_logical::<f32>(scale));
        let place = Rect::from_min_size(pos2(at.x, at.y), vec2(size.width, size.height));
        all.push(Screen { index, name, pixels, place, here: here.as_ref() == Some(&monitor) });
    }
    all
}

#[cfg(not(target_os = "macos"))]
fn name(monitor: &winit::monitor::MonitorHandle) -> Option<String> {
    monitor.name()
}

/// As System Settings calls it, which for a TV is the name of the TV.
#[cfg(target_os = "macos")]
fn name(monitor: &winit::monitor::MonitorHandle) -> Option<String> {
    use objc2_foundation::{MainThreadMarker, NSNumber, ns_string};
    use winit::platform::macos::MonitorHandleExtMacOS;
    let screens = objc2_app_kit::NSScreen::screens(MainThreadMarker::new()?);
    let mine = screens.iter().find(|s| {
        let number = s.deviceDescription().objectForKey(ns_string!("NSScreenNumber"));
        number.and_then(|n| n.downcast::<NSNumber>().ok()).is_some_and(|n| n.unsignedIntValue() == monitor.native_id())
    })?;
    Some(mine.localizedName().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat(id: u32, end: f64, rate: f64) -> Seat {
        let scroll = Scroll { end, rate, ..Scroll::default() };
        Seat { id, board: Arc::new(Mutex::new(Board { scroll, ..Board::default() })), ..Seat::default() }
    }

    #[test]
    fn they_roll_with_the_clock_and_together() {
        // The second has letters twice as large, so twice as many lines.
        let all = Prompter { on: true, seats: vec![seat(1, 10.0, 50.0), seat(2, 20.0, 100.0)], ..Prompter::default() };
        let at = || all.seats.iter().map(|s| lock(&s.board).scroll.now()).collect::<Vec<_>>();
        assert!(!all.running());
        all.play(true);
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(at()[0] >= 3.0, "{:?}", at());
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!((at(), all.running()), (vec![10.0, 20.0], false));
        // Once more from the start, and back never leaves the script.
        all.play(true);
        assert!(at()[0] < 5.0);
        all.play(false);
        all.step(-20.0);
        assert!(at()[0] == 0.0 && at()[1] < 1.0, "{:?}", at());
        all.seats.iter().for_each(|s| lock(&s.board).move_to(0.0, false));
        all.step(4.0);
        assert_eq!(at(), [4.0, 8.0]);
    }

    #[test]
    fn everyone_finds_their_own_part() {
        let ctx = Context::default();
        theme::apply(&ctx);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let all = vec!["Dave".to_owned(), "Person 2".to_owned()];
        let script = "Welcome.\nperson 2: Hi there.\nGlad to be here.\nDave: Three things: one.\nEveryone: Bye!".to_owned();
        let others = |me: &str| -> Vec<bool> {
            wrap(&ctx, &Reading { script: script.clone(), me: me.into(), all: all.clone() }, 3.0)
                .iter()
                .map(|l| l.other)
                .collect()
        };
        assert_eq!(others("Dave"), [false, true, true, false, false]);
        assert_eq!(others("Person 2"), [false, false, false, true, false]);
    }

    #[test]
    fn a_monitor_belongs_to_one_person() {
        let mut settings = Settings::default();
        while settings.add().is_some() {}
        assert_eq!(settings.people.len(), MOST);
        settings.seat(0, "TV");
        settings.seat(1, "TV");
        settings.seat(2, WEB);
        settings.seat(3, WEB);
        let screens: Vec<&str> = settings.people.iter().map(|p| p.screen.as_str()).take(4).collect();
        assert_eq!(screens, ["", "TV", WEB, WEB]);
        // Who comes after somebody left gets the free number, and a damaged file is put right.
        settings.people.remove(1);
        let new = settings.add().unwrap();
        assert_eq!(settings.people[new].id, 2);
        settings.people[3].id = 1;
        settings.tidy();
        let mut ids: Vec<u32> = settings.people.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), MOST);
    }
}
