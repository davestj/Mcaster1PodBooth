// SPDX-License-Identifier: GPL-3.0-or-later
//! Preferences: everything about PodBooth itself, in one window. What belongs to a show or an episode stays in its room.

use eframe::egui::{self, ComboBox, Id, Modal, RichText, ScrollArea, Ui, WidgetInfo, vec2};
use podbooth_audio::{Device, Output};

use crate::cohost;
use crate::live;
use crate::parts::{self, dim};
use crate::place;
use crate::state::State;
use crate::theme::{self, GREEN, RED_TEXT};
use crate::updates::{self, Release};
use crate::wizard::Wizard;
use crate::work::{self, Job};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Sound,
    Teleprompter,
    Net,
    Ai,
    Web,
    Files,
    About,
}

impl Page {
    pub const ALL: [Self; 8] =
        [Self::General, Self::Sound, Self::Teleprompter, Self::Net, Self::Ai, Self::Web, Self::Files, Self::About];

    pub fn label(self) -> &'static str {
        ["General", "Sound", "Teleprompter", "PodCasterNet", "AI co-host", "Web server", "Files", "About"][self as usize]
    }

    pub fn from_option(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.label().to_lowercase().starts_with(&name.to_lowercase()) && !name.is_empty())
    }
}

#[derive(Default)]
pub struct Prefs {
    page: Option<Page>,
    /// Where it was closed.
    last: Option<Page>,
    /// Where sound can be heard. `None` while we look.
    outputs: Option<Vec<Output>>,
    looking: Option<Job<anyhow::Result<Vec<Output>>>>,
    asking: Option<Job<anyhow::Result<Release>>>,
    release: Option<Result<Release, String>>,
    /// Asked by itself at the start: only something new is worth a word.
    quietly: bool,
}

impl Prefs {
    pub fn is_open(&self) -> bool {
        self.page.is_some()
    }

    pub fn page(&self) -> Option<Page> {
        self.page
    }

    /// Where it was last time.
    pub fn open(&mut self) {
        self.open_at(self.last.unwrap_or(Page::General));
    }

    pub fn open_at(&mut self, page: Page) {
        if page == Page::Sound && self.page != Some(Page::Sound) {
            self.look();
        }
        self.page = Some(page);
    }

    fn close(&mut self) {
        self.last = self.page.take();
    }

    fn look(&mut self) {
        (self.outputs, self.looking) = (None, Some(work::outputs()));
    }

    pub fn ask(&mut self, quietly: bool) {
        (self.asking, self.release, self.quietly) = (Some(work::check_updates()), None, quietly);
    }

    /// Takes what came in. Returns a word about a new version that nobody asked for just now.
    pub fn work(&mut self) -> Option<String> {
        if let Some(found) = self.looking.as_ref().and_then(Job::poll) {
            self.looking = None;
            self.outputs = Some(found.ok().and_then(Result::ok).unwrap_or_default());
        }
        let done = self.asking.as_ref().and_then(Job::poll)?;
        (self.asking, self.release) = (None, Some(done.and_then(|r| r.map_err(|e| format!("{e:#}")))));
        let new = self.release.as_ref().and_then(|r| r.as_ref().ok()).filter(|r| r.newer && self.quietly)?;
        Some(format!("Version {} of PodBooth is there. Open Preferences, About.", new.version))
    }

    pub fn waits(&self) -> bool {
        self.asking.is_some() || self.looking.is_some()
    }

    fn about(&mut self, ui: &mut Ui, at_start: &mut bool) {
        ui.label(RichText::new(format!("Mcaster1PodBooth {}", updates::VERSION)).font(theme::heavy(theme::TITLE)));
        dim(ui, "GPL-3.0-or-later. Written in Rust.");
        ui.horizontal(|ui| {
            if self.asking.is_some() {
                ui.spinner();
            } else if ui.button("Check for updates").on_hover_text("Asks mcaster1.com. Nothing about you is sent.").clicked() {
                self.ask(false);
            }
            if ui.button("Open its page").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(updates::PAGE));
            }
        });
        match &self.release {
            Some(Ok(r)) if r.newer => {
                ui.label(RichText::new(format!("Version {} of {} is there", r.version, r.date)).color(GREEN));
                ui.label(&r.notes);
            }
            Some(Ok(_)) => drop(ui.label("You have the newest version.")),
            Some(Err(why)) => drop(ui.label(RichText::new(why).color(RED_TEXT))),
            None => {}
        }
        ui.checkbox(at_start, "Check for updates when PodBooth starts")
            .on_hover_text("Asks mcaster1.com and tells you about a new version. Nothing is downloaded or installed by itself.");
    }
}

pub fn show(ui: &mut Ui, state: &mut State) {
    let Some(page) = state.prefs.page else { return };
    let screen = ui.ctx().content_rect();
    let mut chosen = page;
    let mut done = false;
    let modal = Modal::new(Id::unique("preferences")).show(ui.ctx(), |ui| {
        let width = (screen.width() - 40.0).min(660.0);
        ui.set_width(width);
        parts::heading(ui, "Preferences");
        ui.add_space(4.0);
        let tall = (screen.height() - 130.0).clamp(120.0, 430.0);
        let mut pages = |ui: &mut Ui, wide: f32| {
            for p in Page::ALL {
                let tab = egui::Button::selectable(p == page, p.label()).min_size(vec2(wide, theme::BUTTON));
                if ui.add(tab).clicked() {
                    chosen = p;
                }
            }
        };
        let mut body = |ui: &mut Ui, tall: f32| {
            ScrollArea::vertical().id_salt(page.label()).max_height(tall).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(ui.available_width() - 10.0);
                ui.spacing_mut().item_spacing.y = theme::GAP;
                contents(ui, state, page);
            });
        };
        // Places that don't depend on what is in them, so that nothing moves under the mouse.
        let (place, _) = ui.allocate_exact_size(vec2(width, tall), egui::Sense::hover());
        let gap = 2.0 * theme::GAP;
        if width < 480.0 {
            let (above, below) = place.split_top_bottom_at_y(place.top() + 3.0 * (theme::BUTTON + theme::GAP));
            parts::within(ui, "pages", above, |ui| ui.horizontal_wrapped(|ui| pages(ui, 0.0)));
            parts::within(ui, "page", below, |ui| body(ui, below.height()));
        } else {
            let (left, right) = place.split_left_right_at_x(place.left() + 120.0);
            parts::within(ui, "pages", left, |ui| pages(ui, 120.0));
            ui.painter().vline(left.right() + theme::GAP, place.y_range(), egui::Stroke::new(1.0, theme::EDGE));
            let right = right.with_min_x(right.left() + gap);
            parts::within(ui, "page", right, |ui| body(ui, right.height()));
        }
        ui.separator();
        ui.horizontal(|ui| {
            done = ui.button("Done").clicked();
            dim(ui, "Everything here is saved by itself.");
        });
    });
    // Not while the number of another PodBooth lies above it.
    let away = modal.should_close() && state.booths.net.pairing().is_none();
    // A page may have opened something else.
    if state.prefs.page == Some(page) {
        if done || away {
            state.prefs.close();
        } else if chosen != page {
            state.prefs.open_at(chosen);
        }
    }
}

fn contents(ui: &mut Ui, state: &mut State, page: Page) {
    match page {
        Page::General => general(ui, state),
        Page::Sound => sound(ui, state),
        Page::Teleprompter => teleprompter(ui, state),
        Page::Net => {
            dim(
                ui,
                "Several PodBooths do one show. The hostmaster runs it, and everyone else gets their script on their own screen.",
            );
            state.booths.controls(ui, &mut state.settings.prompter);
        }
        Page::Ai => cohost::controls(ui, state),
        Page::Web => {
            dim(
                ui,
                "PodBooth is a website of its own. Its admin area opens in the browser of this computer, and has a guide for \
                 making your studio reachable from the internet.",
            );
            state.studio.controls(ui);
        }
        Page::Files => files(ui, state),
        Page::About => {
            let State { prefs, settings, .. } = state;
            prefs.about(ui, &mut settings.check_updates);
        }
    }
}

fn general(ui: &mut Ui, state: &mut State) {
    let settings = &mut state.settings;
    ui.label("Size of everything");
    ui.horizontal_wrapped(|ui| {
        for percent in [80, 100, 125, 150, 200] {
            let scale = percent as f32 / 100.0;
            if ui.selectable_label((settings.scale - scale).abs() < 0.01, format!("{percent}%")).clicked() {
                settings.scale = scale;
            }
        }
    });
    ui.checkbox(&mut settings.still, "Reduce motion");
    ui.checkbox(&mut settings.plain, "Plain background").on_hover_text("Without the 3D booth, which also saves power");
}

/// A list with a name that stays visible. Returns what was picked.
fn list(
    ui: &mut Ui,
    name: &str,
    shown: &str,
    on: bool,
    chosen: Option<&str>,
    all: &[(String, String)],
) -> Option<Option<String>> {
    let mut pick = None;
    ui.label(RichText::new(name).size(theme::SMALL).color(theme::DIM));
    ui.add_enabled_ui(on, |ui| {
        let combo = ComboBox::from_id_salt(name).width(280.0).truncate().selected_text(shown).show_ui(ui, |ui| {
            if ui.selectable_label(chosen.is_none(), "The system's choice").clicked() {
                pick = Some(None);
            }
            for (id, text) in all {
                if ui.selectable_label(chosen == Some(id), text).clicked() {
                    pick = Some(Some(id.clone()));
                }
            }
        });
        combo.response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, on, name));
    });
    pick
}

/// What a list shows: the chosen device, also if it isn't there.
fn shown(chosen: Option<&str>, all: &[(String, String)], known: bool) -> String {
    match chosen {
        None => "The system's choice".to_owned(),
        Some(id) => match all.iter().find(|(i, _)| i == id) {
            Some((_, name)) => name.clone(),
            None if known => "Not connected now".to_owned(),
            None => "Looking for it".to_owned(),
        },
    }
}

fn sound(ui: &mut Ui, state: &mut State) {
    let free = !state.recording();
    let inputs: Vec<(String, String)> = state.inputs.iter().map(|d: &Device| (d.id.clone(), d.name.clone())).collect();
    let chosen = state.settings.input.clone();
    let text = shown(chosen.as_deref(), &inputs, !inputs.is_empty());
    if let Some(id) = list(ui, "Microphone or sound interface", &text, free, chosen.as_deref(), &inputs) {
        state.choose_input(id);
    }
    let known = state.prefs.outputs.is_some();
    let outputs: Vec<(String, String)> = state.prefs.outputs.iter().flatten().map(|d| (d.id.clone(), d.name.clone())).collect();
    let chosen = state.settings.output.clone();
    let text = shown(chosen.as_deref(), &outputs, known);
    if let Some(id) = list(ui, "Headphones or loudspeakers", &text, free, chosen.as_deref(), &outputs) {
        state.choose_output(id);
    }
    if !free {
        dim(ui, "Both stay as they are until the recording ends.");
    } else if ui.button("Look again").on_hover_text("After you connected something").clicked() {
        state.prefs.look();
    }
    dim(ui, "Which microphones are recorded, and their names, is chosen in Record.");
    ui.separator();
    ui.checkbox(&mut state.settings.hear, "Hear yourself")
        .on_hover_text("Plays the microphones on your headphones while you are in Record. With loudspeakers it would howl.");
    parts::slider(ui, "Volume in your headphones", &mut state.settings.hear_gain, -30.0..=12.0, " dB");
    ui.separator();
    live::hearing(ui, &state.live, &mut state.settings);
}

fn teleprompter(ui: &mut Ui, state: &mut State) {
    let settings = &mut state.settings.prompter;
    parts::slider(ui, "Words in a minute", &mut settings.speed, 60.0..=240.0, "");
    ui.checkbox(&mut settings.along, "Rolls with the recording");
    ui.separator();
    for person in &mut settings.people {
        ui.push_id(person.id, |ui| {
            ui.horizontal_wrapped(|ui| {
                parts::slider(ui, &format!("Letters of {}", person.name), &mut person.size, 2.5..=12.0, " %");
                ui.checkbox(&mut person.mirror, "Mirrored").on_hover_text("For a pane of glass in front of the camera");
            });
        });
    }
    if ui.button("Connect a screen or TV").clicked() {
        state.prefs.close();
        state.wizard = Some(Wizard::new(state, 0));
    }
    dim(ui, "Who reads on which screen is chosen in Record, below Teleprompter.");
}

fn files(ui: &mut Ui, state: &mut State) {
    ui.label("Your shows and recordings are in");
    ui.label(RichText::new(state.library().display().to_string()).monospace().size(theme::SMALL));
    let free = !state.busy();
    ui.add_enabled_ui(free, |ui| {
        ui.horizontal_wrapped(|ui| {
            let about = "For example on a larger disk. Shows that exist already stay where they are.";
            if ui.button("Choose another folder").on_hover_text(about).clicked()
                && let Some(folder) = rfd::FileDialog::new().set_directory(state.library()).pick_folder()
            {
                // Before anything is recorded, not after.
                if state.attempt(place::try_folder(&folder)).is_some() {
                    state.choose_library(Some(folder));
                }
            }
            if state.settings.library.is_some() && ui.button("Back to the usual folder").clicked() {
                state.choose_library(None);
            }
            if ui.button("Show the folder").clicked() {
                let opened = work::reveal(&state.library());
                state.attempt(opened);
            }
        });
    });
    if !free {
        dim(ui, "The folder can be changed when the recording or the upload is done.");
    }
    dim(ui, "PodBooth shows what is in this folder. To move older shows, copy their folders there yourself.");
    ui.separator();
    dim(ui, format!("These preferences are in {}", state.folder.join("settings.toml").display()));
}
