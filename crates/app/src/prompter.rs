// SPDX-License-Identifier: GPL-3.0-or-later
//! The teleprompter: a script that rolls by itself on a second screen, in a window, or on a TV. Everything that shows it
//! computes its place from the same clock, so nothing has to be sent while it rolls.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use eframe::egui::{
    Align2, Color32, Context, FontId, Key, Mesh, Painter, Rect, Shape, Stroke, StrokeKind, Ui, ViewportBuilder, ViewportId,
    epaint, pos2, vec2,
};
use serde::{Deserialize, Serialize};

use crate::parts;
use crate::theme::{self, BLUE, GOLD, RED};
use crate::web::Server;

/// Parts of the width: the empty edge on both sides, and the height of a line for letters of size 1.
pub const EDGE: f32 = 0.06;
pub const LEADING: f32 = 1.3;
/// How far down the line is that one reads.
pub const READING: f32 = 0.36;

/// Stands for the browsers of other devices, among the names of screens.
pub const WEB: &str = "Phone, tablet or browser";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Name of the screen. Empty: a window that can be moved.
    pub screen: String,
    /// Words in a minute.
    pub speed: f32,
    /// Size of the letters, in percent of the width of the screen.
    pub size: f32,
    /// For a pane of glass in front of the camera.
    pub mirror: bool,
    /// Starts and stops with the recording.
    pub along: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { screen: String::new(), speed: 130.0, size: 5.5, mirror: false, along: true }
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

/// What every screen shows.
#[derive(Debug, Clone, Default)]
pub struct Board {
    pub lines: Arc<Vec<String>>,
    pub scroll: Scroll,
    pub size: f32,
    pub mirror: bool,
    pub on_air: bool,
    /// Rises with every change.
    pub version: u64,
    /// Its window was closed.
    closed: bool,
    /// Name of the screen, while the test picture is on it.
    test: Option<String>,
}

impl Board {
    pub fn testing(&self) -> bool {
        self.test.is_some()
    }

    #[cfg(test)]
    pub fn load(&mut self, lines: Vec<String>, rate: f64) {
        self.scroll.end = lines.len().saturating_sub(1) as f64;
        self.scroll.rate = rate;
        self.lines = Arc::new(lines);
        self.version += 1;
    }

    pub fn set_test(&mut self, screen: Option<String>) {
        self.test = screen;
        self.version += 1;
    }

    pub fn play(&mut self, run: bool) {
        // At the end it begins again.
        let at = if run && self.scroll.now() >= self.scroll.end { 0.0 } else { self.scroll.now() };
        self.scroll.set(at, run);
        self.version += 1;
    }

    pub fn step(&mut self, lines: f64) {
        self.scroll.set((self.scroll.now() + lines).round(), self.scroll.running());
        self.version += 1;
    }

    /// The same keys here and in the main window. Page keys are what remote controls for slides send.
    pub fn keys(&mut self, ctx: &Context) {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if pressed(Key::Space) {
            self.play(!self.scroll.running());
        }
        for (key, lines) in [(Key::ArrowUp, -1.0), (Key::ArrowDown, 1.0), (Key::PageUp, -4.0), (Key::PageDown, 4.0)] {
            if pressed(key) {
                self.step(lines);
            }
        }
        if pressed(Key::Home) {
            self.scroll.set(0.0, false);
            self.version += 1;
        }
    }
}

pub type Shared = Arc<Mutex<Board>>;
type Photo = Box<dyn FnOnce(&Context) + Send>;

pub fn lock(board: &Shared) -> MutexGuard<'_, Board> {
    board.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A monitor, or a TV that the system uses as one.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub index: usize,
    pub name: String,
    pub pixels: (u32, u32),
    /// PodBooth's own window is on it.
    pub here: bool,
}

#[derive(Default)]
pub struct Prompter {
    pub board: Shared,
    pub on: bool,
    pub screens: Vec<Screen>,
    looked: Option<Instant>,
    /// For other devices, while they are what is chosen.
    pub web: Option<Result<Server, String>>,
    made_of: Option<(String, Settings)>,
    /// Takes a picture of it, once.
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

    pub fn chosen(&self, settings: &Settings) -> Option<&Screen> {
        self.screens.iter().find(|s| s.name == settings.screen)
    }

    /// Brings the script and the settings to the screens.
    pub fn update(&mut self, ctx: &Context, script: &str, settings: &Settings, on_air: bool) {
        if !self.on || settings.screen != WEB {
            self.web = None;
        } else if self.web.is_none() {
            self.web = Some(Server::start(self.board.clone()).map_err(|e| format!("{e:#}")));
        }
        if !self.on {
            return;
        }
        let mut board = lock(&self.board);
        if std::mem::take(&mut board.closed) {
            board.play(false);
            drop(board);
            self.on = false;
            return;
        }
        let mut changed = board.on_air != on_air;
        board.on_air = on_air;
        if self.made_of.as_ref().is_none_or(|(s, k)| s != script || k != settings) {
            let (part, run) = (board.scroll.now() / board.scroll.end.max(1.0), board.scroll.running());
            if self.made_of.as_ref().is_none_or(|(s, k)| s != script || k.size != settings.size) {
                board.lines = Arc::new(wrap(ctx, script, settings.size));
            }
            let words = script.split_whitespace().count().max(1) as f64;
            board.scroll.end = board.lines.len().saturating_sub(1) as f64;
            board.scroll.rate = f64::from(settings.speed) / 60.0 * board.lines.len() as f64 / words;
            let at = part * board.scroll.end;
            board.scroll.set(at, run);
            (board.size, board.mirror) = (settings.size, settings.mirror);
            self.made_of = Some((script.to_owned(), settings.clone()));
            changed = true;
        }
        if changed {
            board.version += 1;
        }
    }

    /// Opens its window, or fills the chosen screen. Has to be called for every picture of the main window.
    pub fn show(&self, ctx: &Context, settings: &Settings) {
        if !self.on || ctx.embed_viewports() {
            return;
        }
        let look = ViewportBuilder::default().with_title("Teleprompter").with_active(false);
        let (id, look) = match self.chosen(settings) {
            Some(screen) => ("prompter screen", look.with_monitor(screen.index).with_decorations(false)),
            None if settings.screen.is_empty() => ("prompter window", look.with_inner_size([960.0, 540.0])),
            // It opens as soon as the screen is there.
            None => return,
        };
        let (board, photo) = (self.board.clone(), self.photo.clone());
        let id = ViewportId::from_hash_of(id);
        ctx.show_viewport_deferred(id, look, move |ui, _| {
            let ctx = ui.ctx().clone();
            let mut now = lock(&board);
            now.keys(&ctx);
            if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
                now.closed = true;
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            let copy = now.clone();
            drop(now);
            paint(ui, ui.max_rect(), &copy);
            if let Some(take) = photo.lock().unwrap_or_else(PoisonError::into_inner).take() {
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

/// Breaks the script into the lines that every screen shows, whatever its shape.
fn wrap(ctx: &Context, script: &str, size: f32) -> Vec<String> {
    const LETTERS: f32 = 20.0;
    let width = (1.0 - 2.0 * EDGE) / (size / 100.0) * LETTERS;
    let galley = ctx.fonts_mut(|f| f.layout(script.trim().to_owned(), theme::heavy(LETTERS), Color32::WHITE, width));
    galley.rows.iter().map(|row| row.glyphs.iter().map(|g| g.chr).collect::<String>().trim().to_owned()).collect()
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
        words(letters * 1.9, name, area.width() * 0.025, GOLD);
        return;
    }
    let tall = letters * LEADING;
    let line = area.top() + area.height() * READING;
    let at = board.scroll.now();
    let mut shapes = Vec::new();
    ctx.fonts_mut(|fonts| {
        for (i, words) in board.lines.iter().enumerate() {
            let y = line + (i as f64 - at) as f32 * tall;
            if y < area.top() - tall || y > area.bottom() + tall || words.is_empty() {
                continue;
            }
            let color = if (i as f64) < at - 0.6 { Color32::from_gray(110) } else { Color32::WHITE };
            let place = pos2(area.left() + area.width() * EDGE, y);
            shapes.push(Shape::text(fonts, place, Align2::LEFT_CENTER, words, theme::heavy(letters), color));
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
        all.push(Screen { index, name, pixels, here: here.as_ref() == Some(&monitor) });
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

    #[test]
    fn it_rolls_with_the_clock() {
        let mut board = Board { scroll: Scroll { end: 10.0, rate: 50.0, ..Scroll::default() }, ..Board::default() };
        assert!(!board.scroll.running());
        board.play(true);
        std::thread::sleep(std::time::Duration::from_millis(60));
        let at = board.scroll.now();
        assert!((3.0..10.0).contains(&at) || at == 10.0, "{at}");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!((board.scroll.now(), board.scroll.running()), (10.0, false));
        // Once more from the start, and back never leaves the script.
        board.play(true);
        assert!(board.scroll.now() < 5.0);
        board.play(false);
        board.step(-20.0);
        assert_eq!(board.scroll.now(), 0.0);
    }
}
