// SPDX-License-Identifier: GPL-3.0-or-later
//! Guides through connecting a TV or a monitor for the teleprompter, until its owner has seen the test picture on it.

use std::process::Command;

use eframe::egui::{self, Id, Modal, RichText, ScrollArea, Ui};

use crate::finder::Finder;
use crate::parts::{self, dim, heading, main_button};
use crate::prompter::{self, Screen};
use crate::rooms::row;
use crate::state::State;
use crate::theme::{GOLD, GREEN};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Wireless,
    Cable,
    Browser,
}

pub struct Wizard {
    /// Whose screen it is, by their place in the list.
    who: usize,
    way: Option<Way>,
    finder: Option<Finder>,
    /// The TV that was picked in the list.
    tv: Option<String>,
    /// The screens when it began. A new one is what was just connected.
    known: Vec<String>,
    /// The screen that shows the test picture.
    trying: Option<String>,
    /// How the teleprompter was, for when this is broken off.
    before: (bool, String),
}

impl Wizard {
    pub fn new(state: &State, who: usize) -> Self {
        Self {
            who,
            way: None,
            finder: None,
            tv: None,
            known: others(state).into_iter().map(|s| s.name).collect(),
            trying: None,
            before: (state.prompter.on, screen_of(state, who)),
        }
    }

    /// For pictures of it.
    pub fn at(mut self, state: &mut State, way: &str) -> Self {
        if way == "web" {
            self.open_page(state);
        }
        self
    }

    fn open_page(&mut self, state: &mut State) {
        self.way = Some(Way::Browser);
        self.put(state, prompter::WEB);
    }

    /// Returns false when it is over.
    pub fn show(&mut self, ui: &mut Ui, state: &mut State) -> bool {
        let screens = others(state);
        self.known.retain(|k| screens.iter().any(|s| s.name == *k));
        if self.trying.is_none()
            && matches!(self.way, Some(Way::Wireless | Way::Cable))
            && let Some(new) = screens.iter().find(|s| !self.known.contains(&s.name))
        {
            self.try_out(state, new.name.clone());
        }
        // Pulled out, or the TV was switched off.
        if self.trying.as_ref().is_some_and(|t| !screens.iter().any(|s| s.name == *t)) {
            self.back(state);
        }
        let mut open = true;
        let modal = Modal::new(Id::unique("wizard")).show(ui.ctx(), |ui| {
            ui.set_width(440.0_f32.min(ui.ctx().content_rect().width() - 60.0));
            ui.set_max_height(ui.ctx().content_rect().height() - 60.0);
            ScrollArea::vertical().show(ui, |ui| {
                open = match (self.trying.clone(), self.way) {
                    (Some(name), _) => self.test(ui, state, &name),
                    (None, Some(Way::Wireless)) => self.wireless(ui),
                    (None, Some(Way::Cable)) => self.cable(ui),
                    (None, Some(Way::Browser)) => self.browser(ui, state),
                    (None, None) => self.choose(ui, state, &screens),
                };
            });
        });
        if open && modal.should_close() {
            open = false;
            self.back(state);
        }
        if !open {
            state.prompter.trying = None;
        }
        open
    }

    /// The screen is theirs, with the test picture on it.
    fn put(&self, state: &mut State, screen: &str) {
        state.settings.prompter.seat(self.who, screen);
        state.prompter.trying = state.settings.prompter.people.get(self.who).map(|p| p.id);
        state.prompter.on = true;
        if let Some(seat) = state.prompter.seats.get_mut(self.who) {
            seat.closed = false;
        }
    }

    /// Goes on with somebody who has no screen yet, or somebody new.
    fn next(&self, ui: &mut Ui, state: &mut State) -> Option<Self> {
        let people = &mut state.settings.prompter.people;
        let waiting = people.iter().position(|p| p.screen.is_empty());
        let word = waiting.map_or("Yes, and add another person".to_owned(), |i| format!("Yes, now {}", people[i].name));
        if (waiting.is_none() && people.len() >= prompter::MOST) || !ui.button(word).clicked() {
            return None;
        }
        let who = waiting.or_else(|| state.settings.prompter.add())?;
        state.prompter.trying = None;
        Some(Self::new(state, who))
    }

    fn try_out(&mut self, state: &mut State, name: String) {
        self.put(state, &name);
        self.trying = Some(name);
    }

    /// As it was before the test picture.
    fn back(&mut self, state: &mut State) {
        state.prompter.trying = None;
        state.settings.prompter.seat(self.who, &self.before.1);
        state.prompter.on = self.before.0;
        self.known.extend(self.trying.take());
    }

    fn choose(&mut self, ui: &mut Ui, state: &mut State, screens: &[Screen]) -> bool {
        let mut picked = None;
        let people = &state.settings.prompter.people;
        heading(ui, &format!("Connect a screen for {}", people.get(self.who).map_or("the teleprompter", |p| p.name.as_str())));
        for screen in screens {
            let owner = people.iter().enumerate().find(|(i, p)| *i != self.who && p.screen == screen.name);
            let more = owner.map_or("Connected now".to_owned(), |(_, p)| format!("Connected now, for {}", p.name));
            let about = format!("{more}  ·  {} x {}", screen.pixels.0, screen.pixels.1);
            if row(ui, &screen.name, &about, false) {
                picked = Some(screen.name.clone());
            }
        }
        if let Some(name) = picked {
            self.try_out(state, name);
        }
        if row(ui, "A TV over Wi-Fi", "Samsung, LG, Sony, Apple TV and others. No cable needed.", false) {
            self.way = Some(Way::Wireless);
            // Tests don't look around in the network.
            self.finder = if cfg!(all(target_os = "macos", not(test))) { Finder::start() } else { None };
        }
        if row(ui, "A monitor or TV with a cable", "HDMI, USB-C or DisplayPort. The steadiest picture.", false) {
            self.way = Some(Way::Cable);
        }
        if row(ui, "An Android phone or tablet, an iPad, or a TV with a browser", "Scan a code. Nothing to install.", false) {
            self.open_page(state);
        }
        dim(
            ui,
            "Bluetooth can't carry a picture, so a TV connects over Wi-Fi even if it shows up under Bluetooth. A Bluetooth keyboard or a remote control for slides can roll the script, though.",
        );
        if cfg!(any(target_os = "macos", windows)) && ui.button("Pair a Bluetooth remote").clicked() {
            open_settings("x-apple.systempreferences:com.apple.BluetoothSettings", "ms-settings:bluetooth");
        }
        ui.separator();
        !ui.button("Cancel").clicked()
    }

    fn wireless(&mut self, ui: &mut Ui) -> bool {
        heading(ui, "A TV over Wi-Fi");
        if cfg!(target_os = "macos") {
            let found = self.finder.as_mut().map(Finder::names).unwrap_or_default();
            step(ui, 1, "Switch the TV on. It has to be in the same network as this Mac.");
            for name in &found {
                if row(ui, name, "Ready to connect", self.tv.as_ref() == Some(name)) {
                    self.tv = Some(name.clone());
                }
            }
            if found.is_empty() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Looking for TVs").color(GOLD));
                });
            }
            ui.collapsing("My TV isn't in the list", |ui| {
                ui.label("Switch on AirPlay in the settings of the TV. On a Samsung it is under General, Apple AirPlay Settings.");
                ui.label("If macOS asked whether PodBooth may find devices in your network, it has to be allowed: System Settings, Privacy & Security, Local Network.");
                ui.label("An older TV can use an Apple TV box, or a cable.");
            });
            let tv = self.tv.as_ref().or(found.first()).map_or("your TV", String::as_str);
            step(
                ui,
                2,
                &format!("Open Control Center at the top right of the Mac's screen, then Screen Mirroring, and choose {tv}."),
            );
            dim(ui, "The first time, the TV shows a code to type on the Mac.");
            step(ui, 3, "In the same menu, choose Use As Separate Display. Otherwise the TV only repeats the Mac's screen.");
            if ui.button("Open the display settings").on_hover_text("Another way: the + there can add the TV too").clicked() {
                open_settings("x-apple.systempreferences:com.apple.Displays-Settings.extension", "");
            }
        } else if cfg!(windows) {
            step(ui, 1, "Switch the TV on, in the same network as this computer.");
            step(ui, 2, "Press the Windows key and K, and choose the TV.");
            step(ui, 3, "Press the Windows key and P, and choose Extend. Otherwise the TV only repeats this screen.");
            if ui.button("Open the display settings").clicked() {
                open_settings("", "ms-settings:display");
            }
        } else {
            step(ui, 1, "Switch the TV on, in the same network as this computer.");
            step(ui, 2, "Connect it with the tool of your desktop, such as GNOME Network Displays.");
            step(ui, 3, "In the display settings, let it extend this screen, not repeat it.");
        }
        self.waiting(ui)
    }

    fn cable(&mut self, ui: &mut Ui) -> bool {
        heading(ui, "A monitor or TV with a cable");
        step(ui, 1, "Plug the cable into this computer and into the monitor, and switch the monitor on.");
        step(ui, 2, "On a TV, choose that HDMI input with the remote control.");
        step(ui, 3, "If it only repeats this screen, change it to an extended display in the display settings.");
        if cfg!(any(target_os = "macos", windows)) && ui.button("Open the display settings").clicked() {
            open_settings("x-apple.systempreferences:com.apple.Displays-Settings.extension", "ms-settings:display");
        }
        self.waiting(ui)
    }

    fn browser(&mut self, ui: &mut Ui, state: &mut State) -> bool {
        heading(ui, "Phone, tablet or browser");
        let mut viewers = 0;
        match state.prompter.seats.get(self.who).and_then(|s| s.web.as_ref()) {
            Some(Ok(web)) => {
                viewers = web.viewers();
                step(ui, 1, "Bring the device into the same Wi-Fi network as this computer.");
                step(ui, 2, "Point its camera at this code, or type the address into its browser.");
                ui.vertical_centered(|ui| {
                    code(ui, &web.address);
                    ui.add(egui::Label::new(RichText::new(&web.address).monospace()).selectable(true));
                });
                step(ui, 3, "Turn the device sideways, and set its screen to stay on.");
                if cfg!(any(target_os = "macos", windows)) {
                    dim(
                        ui,
                        "If the system asks whether PodBooth may accept incoming connections, allow it. Otherwise the page stays empty.",
                    );
                }
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(crate::theme::RED_TEXT));
            }
            None => {}
        }
        dim(ui, "The page isn't encrypted, so use it in your own network. It is only there while the teleprompter is on.");
        ui.separator();
        ui.horizontal(|ui| {
            if viewers == 0 {
                ui.spinner();
                ui.label(RichText::new("Waiting for the device").color(GOLD));
            } else {
                ui.label(RichText::new("Connected. Do you see the test picture?").color(GREEN));
            }
        });
        ui.horizontal(|ui| {
            if main_button(ui, "Yes, use it", viewers > 0).clicked() {
                return false;
            }
            if viewers > 0
                && let Some(next) = self.next(ui, state)
            {
                *self = next;
                return true;
            }
            if ui.button("Other ways").clicked() {
                self.back(state);
                self.way = None;
            }
            if ui.button("Cancel").clicked() {
                self.back(state);
                return false;
            }
            true
        })
        .inner
    }

    fn waiting(&mut self, ui: &mut Ui) -> bool {
        ui.separator();
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Waiting for the new screen. PodBooth notices it by itself.").color(GOLD));
        });
        ui.horizontal(|ui| {
            if ui.button("Other ways").clicked() {
                (self.way, self.finder, self.tv) = (None, None, None);
            }
            !ui.button("Cancel").clicked()
        })
        .inner
    }

    fn test(&mut self, ui: &mut Ui, state: &mut State, name: &str) -> bool {
        heading(ui, "Do you see the test picture?");
        ui.label(RichText::new(format!("{name} is connected.")).color(GREEN));
        ui.label("It should fill the whole screen, with a gold frame that is visible on all four sides.");
        if let Some(person) = state.settings.prompter.people.get_mut(self.who) {
            parts::slider(ui, "Size of the letters", &mut person.size, 2.5..=12.0, " %");
        }
        dim(ui, "Go to where you will sit. You should read the words on it without effort.");
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if main_button(ui, "Yes, use this screen", true).clicked() {
                state.tell(format!("The teleprompter is on {name}. PodBooth remembers it."), false);
                return false;
            }
            if let Some(next) = self.next(ui, state) {
                *self = next;
                return true;
            }
            if ui.button("No, try another").clicked() {
                self.back(state);
                self.way = None;
            }
            true
        })
        .inner
    }
}

fn screen_of(state: &State, who: usize) -> String {
    state.settings.prompter.people.get(who).map(|p| p.screen.clone()).unwrap_or_default()
}

/// Every screen but the one with this window.
fn others(state: &State) -> Vec<Screen> {
    state.prompter.screens.iter().filter(|s| !s.here).cloned().collect()
}

/// An address for cameras to read.
fn code(ui: &mut Ui, address: &str) {
    let Ok(code) = qrcode::QrCode::new(address) else { return };
    let (width, cells) = (code.width(), code.to_colors());
    // The white edge belongs to it.
    let cell = 4.0;
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat((width + 8) as f32 * cell), egui::Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Code with the address"));
    ui.painter().rect_filled(rect, 4, egui::Color32::WHITE);
    for (i, _) in cells.iter().enumerate().filter(|(_, c)| **c == qrcode::Color::Dark) {
        let at = rect.min + egui::vec2((i % width + 4) as f32, (i / width + 4) as f32) * cell;
        ui.painter().rect_filled(egui::Rect::from_min_size(at, egui::Vec2::splat(cell)), 0, egui::Color32::BLACK);
    }
}

fn step(ui: &mut Ui, number: u32, text: &str) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(number.to_string()).font(crate::theme::heavy(crate::theme::BODY)).color(GOLD));
        ui.add(egui::Label::new(text).wrap());
    });
}

fn open_settings(mac: &str, windows: &str) {
    let (program, page) = if cfg!(target_os = "macos") { ("open", mac) } else { ("explorer", windows) };
    if !page.is_empty() {
        // Not worth a message: the steps say how to get there without it.
        let _ = Command::new(program).arg(page).spawn();
    }
}
