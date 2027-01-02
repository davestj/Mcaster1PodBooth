// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, Frame, Id, Key, Modal, Rect, RichText, Stroke, Ui, ViewportCommand, ViewportId, vec2};
use podbooth_scene::Booth;
use podbooth_voice::Talk;

use crate::Options;
use crate::backstage;
use crate::icons::{self, Icon, Icons};
use crate::live::Held;
use crate::parts::{self, within};
use crate::prompter;
use crate::rooms;
use crate::state::{Room, State};
use crate::theme::{self, DIM, EDGE, GAP, GLASS, GOLD, GREEN, RED, RED_TEXT, Size, TEXT};
use crate::updates::{self, Release};
use crate::wizard::Wizard;
use crate::work::{self, Job};

const SAMPLES: u16 = 4;
/// Before a picture is taken, so that everything has settled.
const SETTLED: u32 = 40;

type Failure = Arc<Mutex<Option<String>>>;

fn folder() -> Result<PathBuf, String> {
    if let Some(folder) = std::env::var_os("MC1PODBOOTH_DIR") {
        return Ok(folder.into());
    }
    let dirs = directories::UserDirs::new().ok_or("there is no home folder")?;
    let music = dirs.audio_dir().map_or_else(|| dirs.home_dir().join("Music"), Into::into);
    Ok(music.join("Mcaster1PodBooth"))
}

pub fn run(options: Options) -> Result<(), String> {
    let picture = image::load_from_memory(include_bytes!("../assets/app.png")).map_err(|e| e.to_string())?.into_rgba8();
    let icon = egui::IconData { width: picture.width(), height: picture.height(), rgba: picture.into_raw() };
    let folder = folder()?;
    let _lock = podbooth_core::lock(&folder).map_err(|e| format!("{e:#}"))?;
    let native = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        multisampling: SAMPLES,
        viewport: egui::ViewportBuilder::default()
            .with_title("Mcaster1PodBooth")
            .with_app_id("com.mcaster1.podbooth")
            .with_icon(icon)
            .with_inner_size(options.size.unwrap_or([1180.0, 760.0]))
            .with_min_inner_size([640.0, 480.0])
            // Pictures are taken while someone works at this computer.
            .with_active(options.screenshot.is_none()),
        ..Default::default()
    };
    let failure: Failure =
        Arc::new(Mutex::new(options.screenshot.is_some().then(|| "the window closed before the picture was taken".to_owned())));
    let result = failure.clone();
    eframe::run_native(
        "Mcaster1PodBooth",
        native,
        Box::new(move |cc| {
            let gpu = cc.wgpu_render_state.as_ref().ok_or("there is no graphics device")?;
            podbooth_scene::install(gpu, SAMPLES.into());
            let mut state = State::new(folder);
            state.room = options.room.unwrap_or_default();
            (state.forced_input, state.forced_output) = (options.input, options.output);
            state.record_for = options.record;
            (state.booths.open, state.backstage.open) = (options.booths, options.backstage);
            if options.rehearse {
                state.start_rundown();
            }
            if let Some(cue) = &options.cue {
                state.prompter.cue(&state.settings.prompter, cue);
            }
            state.wizard = options.wizard.map(|way| Wizard::new(&state, 0).at(&mut state, &way));
            let tell_address = options.prompter.as_deref() == Some("web");
            if let Some(screen) = options.prompter {
                state.prompter.on = true;
                let screen = match screen.as_str() {
                    "window" => prompter::WINDOW.to_owned(),
                    "web" => prompter::WEB.to_owned(),
                    _ => screen,
                };
                state.settings.prompter.seat(0, &screen);
            }
            let mut view = View::new(&cc.egui_ctx, state)?;
            view.scene = true;
            Ok(Box::new(App {
                view,
                screenshot: options.screenshot,
                main: options.room.is_some(),
                tell_address,
                record: options.record,
                wait: options.wait,
                frames: 0,
                start: Instant::now(),
                failure,
            }))
        }),
    )
    .map_err(|e| e.to_string())?;
    let failure = result.lock().map_err(|e| e.to_string())?.take();
    failure.map_or(Ok(()), Err)
}

struct App {
    view: View,
    screenshot: Option<PathBuf>,
    /// The picture is of this window, not of the teleprompter.
    main: bool,
    /// Asked for on the command line.
    tell_address: bool,
    record: Option<f64>,
    wait: f64,
    frames: u32,
    start: Instant,
    failure: Failure,
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.view.state.prompter.look(frame.winit_window().map(|w| &**w));
        self.view.logic(ctx);
        if self.tell_address && !self.view.state.prompter.seats.is_empty() {
            for (seat, person) in self.view.state.prompter.seats.iter().zip(&self.view.state.settings.prompter.people) {
                if let Some(Ok(web)) = &seat.web {
                    println!("{}: {}", person.name, web.address);
                }
            }
            self.tell_address = false;
        }
        if self.screenshot.is_none() {
            return;
        }
        self.frames += 1;
        ctx.request_repaint();
        // With a recording, in the middle of it.
        let wait = Duration::from_secs_f64(1.0 + self.wait + self.record.unwrap_or(0.0) * 0.6);
        if self.frames > SETTLED
            && self.start.elapsed() > wait
            && let Some(path) = self.screenshot.take()
        {
            let (failure, context) = (self.failure.clone(), ctx.clone());
            let take = move |ctx: &egui::Context| {
                ctx.request_screenshot(move |image| {
                    let [width, height] = image.resolution().map(|n| n as u32);
                    let pixels: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                    let saved = image::save_buffer(&path, &pixels, width, height, image::ColorType::Rgba8);
                    if let Ok(mut failure) = failure.lock() {
                        *failure = saved.err().map(|e| format!("{}: {e}", path.display()));
                    }
                    context.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
                    context.request_repaint_of(ViewportId::ROOT);
                })
            };
            let prompter = &self.view.state.prompter;
            if prompter.on && !self.main {
                *prompter.photo.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(take));
            } else {
                take(ctx);
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.view.ui(ui);
        let state = &self.view.state;
        state.prompter.show(ui.ctx(), state.booths.guest.as_ref().unwrap_or(&state.settings.prompter));
    }

    fn on_exit(&mut self) {
        self.view.state.close();
    }
}

/// The contents of the window. Tests use it without one.
pub struct View {
    pub state: State,
    icons: Icons,
    /// Whether there is a graphics device for the booth.
    pub scene: bool,
    settings_open: bool,
    asking: Option<Job<anyhow::Result<Release>>>,
    release: Option<Result<Release, String>>,
    time: f32,
    level: f32,
    recording: f32,
    dim: f32,
}

impl View {
    pub fn new(ctx: &egui::Context, state: State) -> Result<Self, String> {
        theme::apply(ctx);
        let wake = ctx.clone();
        state.booths.net.on_change(move || wake.request_repaint());
        Ok(Self {
            state,
            icons: Icons::new()?,
            scene: false,
            settings_open: false,
            asking: None,
            release: None,
            time: 0.0,
            level: 0.0,
            recording: 0.0,
            dim: 0.0,
        })
    }

    pub fn logic(&mut self, ctx: &egui::Context) {
        let scale = self.state.settings.scale.clamp(0.8, 2.0);
        if (ctx.zoom_factor() - scale).abs() > 0.004 {
            ctx.set_zoom_factor(scale);
        }
        self.icons.update(ctx);
        let seconds = ctx.input(|i| i.stable_dt).min(0.1);
        self.state.update(seconds);
        for news in self.state.booths.net.news() {
            self.state.tell(news.text, news.bad);
        }
        let on_air = self.state.recording();
        self.state.booths.take(&mut self.state.prompter, &self.state.settings.prompter);
        let given = self.state.booths.reading();
        if let Some((_, _, test)) = &given {
            self.state.prompter.names = *test;
        }
        let live = on_air || given.as_ref().is_some_and(|g| g.1);
        let readings = match given {
            Some((reading, ..)) => vec![reading],
            None if self.state.prompter.on => self.state.readings(),
            None => Vec::new(),
        };
        self.state.prompter.lights = self.state.lights().into_iter().collect();
        let settings = self.state.booths.guest.as_ref().unwrap_or(&self.state.settings.prompter);
        self.state.prompter.update(ctx, settings, readings.clone(), live);
        let title = |t: Option<&String>| t.cloned().unwrap_or_default();
        let show = title(self.state.show().map(|s| &s.info.title));
        let episode = title(self.state.episode().map(|e| &e.info.title));
        self.state.studio.tell(&show, &episode, on_air);
        self.state.booths.give(
            &self.state.prompter,
            &self.state.settings.prompter,
            &readings,
            (&show, &episode),
            on_air,
            |person, desk| {
                self.state.together.orders(desk);
                desk.running = self.state.running(person);
                let booth = self.state.settings.prompter.people.iter().find(|p| p.id == person).and_then(|p| p.booth());
                desk.muted = booth.is_some_and(|b| self.state.live.muted.contains(b));
            },
        );
        self.keys(ctx);

        let still = self.state.settings.still || ctx.global_style().animation_time == 0.0;
        let toward = |now: f32, to: f32, speed: f32| if still { to } else { now + (to - now) * (seconds * speed).min(1.0) };
        let in_booth = self.state.room == Room::Record;
        self.level = toward(self.level, self.state.voice(), 14.0);
        self.recording = toward(self.recording, f32::from(self.state.recording()), 6.0);
        self.dim = toward(self.dim, f32::from(!in_booth), 7.0);
        if !still && in_booth {
            self.time += seconds;
        }
        let moving = (self.dim - f32::from(!in_booth)).abs() > 0.01;
        if self.state.alive() || moving {
            ctx.request_repaint();
        } else {
            // For what is saved a moment later, and messages that go away.
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        // Let go of, also when something else takes the keys.
        self.state.live.keys = Held::default();
        if ctx.egui_wants_keyboard_input()
            || self.state.question.is_some()
            || self.settings_open
            || self.state.studio.open
            || self.state.booths.open
            || self.state.booths.net.pairing().is_some()
            || self.state.wizard.is_some()
        {
            return;
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key) && i.modifiers.is_none());
        let held = |key| ctx.input(|i| i.focused && i.key_down(key) && i.modifiers.is_none());
        self.state.live.keys = Held { cough: held(Key::C), talk: held(Key::T).then_some(Talk::Everyone) };
        for (key, room) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4].into_iter().zip(Room::ALL) {
            if pressed(key) {
                self.state.room = room;
            }
        }
        if pressed(Key::M) {
            self.state.add_marker();
        }
        const PADS: [Key; 12] =
            [Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12];
        if self.state.room == Room::Record {
            for (i, key) in PADS.into_iter().enumerate() {
                if pressed(key) {
                    self.state.press(i);
                }
            }
        }
        if self.state.room == Room::Record && self.state.prompter.on && ctx.memory(|m| m.focused()).is_none() {
            self.state.prompter.keys(ctx);
        }
        if self.state.room == Room::Record && pressed(Key::N) {
            self.state.go_segment(true);
        }
        if self.state.room == Room::Record && pressed(Key::R) {
            self.state.toggle_recording();
        }
        if self.state.room == Room::Edit {
            let shift = ctx.input(|i| i.modifiers.shift);
            let command = |key| ctx.input(|i| i.key_pressed(key) && i.modifiers.command);
            if command(Key::Z) {
                if shift { self.state.redo() } else { self.state.undo() }
            }
            if pressed(Key::Delete) || pressed(Key::Backspace) {
                self.state.cut();
            }
            if pressed(Key::Escape) {
                self.state.selection = None;
            }
            for (key, start) in [(Key::I, true), (Key::O, false)] {
                if pressed(key) {
                    self.state.mark(start);
                }
            }
            for (keys, factor) in [([Key::Plus, Key::Equals], 0.5), ([Key::Minus, Key::Minus], 2.0)] {
                if ctx.input(|i| keys.iter().any(|k| i.key_pressed(*k)) && !i.modifiers.command) {
                    self.state.zoom(factor, self.state.at);
                }
            }
            if ctx.memory(|m| m.focused()).is_none() {
                for (key, way) in [(Key::ArrowLeft, -1.0), (Key::ArrowRight, 1.0)] {
                    if ctx.input(|i| i.key_pressed(key) && !i.modifiers.command) {
                        self.state.step(if shift { way * 0.1 } else { way });
                    }
                }
            }
        }
        // A button that has the focus takes the space bar for itself.
        if self.state.room == Room::Edit && pressed(Key::Space) && ctx.memory(|m| m.focused()).is_none() {
            self.state.play_or_pause();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.state.live.draw();
        let window = ui.max_rect();
        let size = Size::of(window.width());
        let edge = if size == Size::Compact { 8.0 } else { 12.0 };
        let inside = window.shrink(edge);
        let bar = theme::BAR;
        let (top, mut area) = inside.split_top_bottom_at_y(inside.top() + bar);
        area.min.y += GAP;
        let mut bottom = Rect::NOTHING;
        if size == Size::Compact {
            (area, bottom) = area.split_top_bottom_at_y(area.bottom() - theme::TABS);
            area.max.y -= GAP;
        }

        if self.scene && !self.state.settings.plain {
            let (center, height) = rooms::stage(&self.state, size, area);
            let booth = Booth { time: self.time, level: self.level, recording: self.recording, dim: self.dim, center, height };
            ui.painter().add(booth.shape(window, ui.ctx().pixels_per_point()));
        } else {
            ui.painter().rect_filled(window, 0, theme::WINDOW);
        }
        if self.recording > 0.01 {
            let line = Stroke::new(4.0, RED.gamma_multiply(self.recording));
            ui.painter().rect_stroke(window, 0, line, egui::StrokeKind::Inside);
        }

        self.bar(ui, top, size);
        if size == Size::Compact {
            ui.painter().rect(bottom, theme::ROUND, GLASS, Stroke::new(1.0, EDGE), egui::StrokeKind::Inside);
            let each = vec2((bottom.width() - 8.0) / 4.0, theme::TABS - 8.0);
            within(ui, "tabs", bottom.shrink(4.0), |ui| self.tabs(ui, each, true));
        }
        match self.state.room {
            Room::Plan => rooms::plan(ui, &mut self.state, size, area),
            Room::Record => rooms::record(ui, &mut self.state, size, area),
            Room::Edit => rooms::edit(ui, &mut self.state, area),
            Room::Publish => rooms::publish(ui, &mut self.state, size, area),
        }
        self.news(ui, area);
        self.windows(ui);
    }

    fn tabs(&mut self, ui: &mut Ui, each: egui::Vec2, below: bool) {
        let icons = [Icon::Plan, Icon::Mic, Icon::Wave, Icon::Antenna];
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = if below { 0.0 } else { 6.0 };
            for (room, icon) in Room::ALL.into_iter().zip(icons) {
                if parts::room_tab(ui, icon, room.label(), self.state.room == room, each, below).clicked() {
                    self.state.room = room;
                }
            }
        });
    }

    fn bar(&mut self, ui: &mut Ui, place: Rect, size: Size) {
        ui.painter().rect(place, theme::ROUND, GLASS, Stroke::new(1.0, EDGE), egui::StrokeKind::Inside);
        within(ui, "bar", place.shrink2(vec2(10.0, 5.0)), |ui| {
            ui.horizontal_centered(|ui| {
                ui.add(icons::icon(ui.ctx(), Icon::App, icons::SMALL));
                ui.label(RichText::new("Mcaster1PodBooth").font(theme::heavy(theme::TITLE - 1.0)).color(TEXT));
                if size != Size::Compact {
                    ui.add_space(GAP);
                    self.tabs(ui, vec2(96.0, theme::BAR - 10.0), false);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if parts::icon_button(ui, Icon::Settings, icons::SMALL, "Settings", true).clicked() {
                        self.settings_open = true;
                    }
                    if self.state.booths.net.port().is_some() {
                        let new = self.state.backstage.unread(&self.state.booths);
                        let text = if new > 0 { format!("Backstage ({new})") } else { "Backstage".to_owned() };
                        let clicked = match new {
                            0 => ui.selectable_label(self.state.backstage.open, text).clicked(),
                            _ => parts::main_button(ui, &text, true).clicked(),
                        };
                        if clicked {
                            self.state.backstage.open = !self.state.backstage.open;
                        }
                    }
                    if let Some((word, open)) = self.state.live.word() {
                        let word = RichText::new(word).font(theme::heavy(theme::SMALL)).color(if open { RED_TEXT } else { GOLD });
                        ui.label(word).on_hover_text("The others in the show hear your microphone");
                    }
                    let show = self.state.show().map(|s| s.info.title.as_str());
                    let episode = self.state.episode().map(|e| e.info.title.as_str());
                    let text = match (show, episode) {
                        (Some(show), Some(episode)) => format!("{show}  ·  {episode}"),
                        (Some(show), None) => show.to_owned(),
                        _ => String::new(),
                    };
                    ui.add(egui::Label::new(RichText::new(text).color(DIM)).truncate());
                });
            });
        });
    }

    fn news(&mut self, ui: &mut Ui, area: Rect) {
        let Some(news) = &self.state.news else { return };
        let (text, bad) = (news.text.clone(), news.bad);
        let mut close = false;
        egui::Area::new(Id::unique("news"))
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, area.bottom() - ui.max_rect().bottom() - 8.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                let line = Stroke::new(1.5, if bad { RED } else { GREEN });
                Frame::new().fill(theme::NAVY).stroke(line).corner_radius(12).inner_margin(12).show(ui, |ui| {
                    let width = (area.width() - 60.0).min(640.0);
                    ui.set_max_width(width);
                    ui.horizontal(|ui| {
                        // The button has its place beside the text, however long that is.
                        ui.vertical(|ui| {
                            ui.set_max_width(width - 62.0);
                            ui.add(egui::Label::new(RichText::new(text).color(if bad { RED_TEXT } else { TEXT })).wrap());
                        });
                        close = ui.button("OK").clicked();
                    });
                });
            });
        if close {
            self.state.news = None;
        }
    }

    fn windows(&mut self, ui: &mut Ui) {
        if let Some(mut wizard) = self.state.wizard.take()
            && wizard.show(ui, &mut self.state)
        {
            self.state.wizard = Some(wizard);
        }
        if let Some(fingerprint) = self.state.question.clone() {
            let modal = Modal::new(Id::unique("host")).show(ui.ctx(), |ui| {
                ui.set_width(400.0);
                parts::heading(ui, "Is this your server?");
                ui.label(format!(
                    "PodBooth has never seen {} before. Nothing was sent yet. Its key is:",
                    self.state.server.address
                ));
                ui.label(RichText::new(&fingerprint).monospace().size(theme::SMALL).color(Color32::WHITE));
                parts::dim(ui, "Compare it with what your host tells you. If it ever changes, PodBooth will refuse to connect.");
                ui.horizontal(|ui| {
                    if parts::main_button(ui, "It is mine, publish", true).clicked() {
                        self.state.publish(Some(fingerprint.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        self.state.question = None;
                    }
                });
            });
            if modal.should_close() {
                self.state.question = None;
            }
        }
        if let Some(done) = self.asking.as_ref().and_then(Job::poll) {
            (self.asking, self.release) = (None, Some(done.and_then(|r| r.map_err(|e| format!("{e:#}")))));
        }
        self.state.studio.show(ui);
        self.state.booths.show(ui, &mut self.state.settings.prompter);
        let state = &mut self.state;
        state.backstage.show(ui, &mut state.booths, &mut state.live, &mut state.prompter, &mut state.settings);
        if let Some(cue) = self.state.booths.cue() {
            backstage::banner(ui, cue);
        }
        if self.settings_open {
            let modal = Modal::new(Id::unique("settings")).show(ui.ctx(), |ui| {
                ui.set_width(340.0);
                parts::heading(ui, "Settings");
                let settings = &mut self.state.settings;
                ui.horizontal(|ui| {
                    ui.label("Size of everything");
                    for percent in [80, 100, 125, 150, 200] {
                        let scale = percent as f32 / 100.0;
                        if ui.selectable_label((settings.scale - scale).abs() < 0.01, format!("{percent}%")).clicked() {
                            settings.scale = scale;
                        }
                    }
                });
                ui.checkbox(&mut settings.still, "Reduce motion");
                ui.checkbox(&mut settings.plain, "Plain background");
                ui.horizontal(|ui| {
                    if ui.button("PodCasterNet").on_hover_text("Do a show with other PodBooths").clicked() {
                        (self.settings_open, self.state.booths.open) = (false, true);
                    }
                    if ui.button("Web server").clicked() {
                        (self.settings_open, self.state.studio.open) = (false, true);
                    }
                });
                ui.add_space(4.0);
                parts::dim(ui, format!("Shows are in {}", self.state.folder.display()));
                ui.horizontal(|ui| {
                    parts::dim(ui, format!("Version {}", updates::VERSION));
                    if self.asking.is_some() {
                        ui.spinner();
                    } else if ui
                        .button("Check for updates")
                        .on_hover_text("Asks mcaster1.com. Nothing about you is sent.")
                        .clicked()
                    {
                        (self.asking, self.release) = (Some(work::check_updates()), None);
                    }
                });
                match &self.release {
                    Some(Ok(r)) if r.newer => {
                        ui.label(RichText::new(format!("Version {} of {} is there", r.version, r.date)).color(GREEN));
                        ui.label(&r.notes);
                        if ui.button("Open its page").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(updates::PAGE));
                        }
                    }
                    Some(Ok(_)) => drop(ui.label("You have the newest version.")),
                    Some(Err(why)) => drop(ui.label(RichText::new(why).color(RED_TEXT))),
                    None => {}
                }
                if ui.button("Close").clicked() {
                    self.settings_open = false;
                }
            });
            if modal.should_close() {
                self.settings_open = false;
            }
        }
    }
}
