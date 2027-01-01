// SPDX-License-Identifier: GPL-3.0-or-later
//! The web server of this studio, as the window sees it.

use std::path::Path;

use eframe::egui::{self, Id, Modal, RichText, Ui};
use podbooth_web::{Info, PORTS, Running, SHORTEST, Shared, own_address};

use crate::parts;
use crate::theme::{GREEN, RED_TEXT};
use crate::updates::VERSION;

pub struct Studio {
    shared: Shared,
    running: Option<Running>,
    problem: Option<String>,
    password: String,
    told: Info,
    pub open: bool,
}

impl Studio {
    /// Starts the server if it was on last time.
    pub fn new(folder: &Path) -> Self {
        let (shared, problem) = match Shared::load(folder) {
            Ok(shared) => (shared, None),
            Err(e) => (Shared::new(folder, podbooth_web::Config::default()), Some(format!("{e:#}"))),
        };
        let mut studio = Self { shared, running: None, problem, password: String::new(), told: Info::default(), open: false };
        if studio.shared.config().on {
            studio.start();
        }
        studio
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    #[cfg(test)]
    pub fn port(&self) -> Option<u16> {
        self.running.as_ref().map(|r| r.port)
    }

    fn start(&mut self) {
        // The old one has to give back its port first.
        self.running = None;
        match Running::start(&self.shared) {
            Ok(running) => (self.running, self.problem) = (Some(running), None),
            Err(e) => self.problem = Some(format!("The web server can't start: {e:#}")),
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut podbooth_web::Config)) {
        if let Err(e) = self.shared.change(change) {
            self.problem = Some(format!("{e:#}"));
        }
    }

    pub fn tell(&mut self, show: &str, episode: &str, recording: bool) {
        if self.running.is_some() && (self.told.show != show || self.told.episode != episode || self.told.recording != recording)
            || self.told.version.is_empty()
        {
            self.told = Info { version: VERSION, show: show.to_owned(), episode: episode.to_owned(), recording };
            self.shared.tell(self.told.clone());
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        if !self.open {
            return;
        }
        let modal = Modal::new(Id::unique("studio")).show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            parts::heading(ui, "Web server");
            parts::dim(
                ui,
                "PodBooth is a website of its own. Its admin area opens in the browser of this computer, and has a guide for \
                            making your studio reachable from the internet.",
            );
            self.controls(ui);
            if ui.button("Done").clicked() {
                self.open = false;
            }
        });
        if modal.should_close() {
            self.open = false;
        }
    }

    fn controls(&mut self, ui: &mut Ui) {
        let config = self.shared.config();
        let new = config.password.is_empty();
        let hint = format!("At least {SHORTEST} characters");
        parts::secret(ui, if new { "Admin password" } else { "New admin password" }, &hint, &mut self.password);
        let long = self.password.chars().count() >= SHORTEST;
        if ui.add_enabled(long, egui::Button::new("Save password")).clicked() {
            match self.shared.set_password(&self.password) {
                Ok(()) => {
                    self.password.clear();
                    self.problem = None;
                    // Whoever is logged in with the old one is logged out.
                    if config.on {
                        self.start();
                    }
                }
                Err(e) => self.problem = Some(format!("{e:#}")),
            }
        }
        if let Some(problem) = &self.problem {
            ui.label(RichText::new(problem).color(RED_TEXT));
        }
        if new {
            return;
        }
        let mut on = config.on;
        if ui.checkbox(&mut on, "Web server on").changed() {
            self.change(|c| c.on = on);
            if on { self.start() } else { (self.running, self.problem) = (None, None) }
        }
        let mut network = config.network;
        ui.add_enabled_ui(on, |ui| {
            let about = "For nginx on another computer. Your system may ask whether PodBooth may accept connections.";
            if ui.checkbox(&mut network, "Others in my network may connect").on_hover_text(about).changed() {
                self.change(|c| c.network = network);
                self.start();
            }
        });
        if let Some(running) = &self.running {
            ui.label(RichText::new(format!("Running at http://localhost:{}", running.port)).color(GREEN));
            if let Some(here) = own_address().filter(|_| network) {
                parts::dim(ui, format!("In your network: https://{here}:{}", running.port));
            }
            if parts::main_button(ui, "Open the admin area", true).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(running.admin()));
            }
        }
        if self.problem.is_some() {
            let about = format!("Takes a free one from {} to {}. nginx then needs the new number.", PORTS.start(), PORTS.end());
            if on && config.port != 0 && ui.button("Look for another port").on_hover_text(about).clicked() {
                self.change(|c| c.port = 0);
                self.start();
            }
        }
    }
}
