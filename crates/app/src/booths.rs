// SPDX-License-Identifier: GPL-3.0-or-later
//! The other PodBooths of the show: who they are, who sits there, and what the hostmaster gives to us.

use std::path::Path;
use std::time::Instant;

use eframe::egui::{self, ComboBox, Id, Modal, RichText, TextEdit, Ui, WidgetInfo, vec2};
use podbooth_net::{Booth, Desk, LONGEST, Link, Net, Part, Role, Roll};
use podbooth_web::{PORTS, own_address};

use crate::parts::{self, dim};
use crate::prompter::{self, Person, Prompter, Reading};
use crate::theme::{self, DIM, GOLD, GREEN, RED_TEXT};
use crate::together::Together;

pub struct Booths {
    pub net: Net,
    pub open: bool,
    /// As they are typed.
    name: String,
    port: String,
    address: String,
    wrong: Option<String>,
    /// How our teleprompter is set up while the hostmaster runs it.
    pub guest: Option<prompter::Settings>,
    /// The last cue, and since when. It goes away by itself if the connection breaks.
    cue: (String, Option<Instant>),
}

/// How a booth is doing, in words.
pub fn state(link: &Link) -> (String, egui::Color32) {
    match link {
        Link::New => ("New".into(), DIM),
        Link::Hostmaster => ("Is a hostmaster".into(), DIM),
        Link::Connecting => ("Looking for it".into(), GOLD),
        Link::Connected => ("Connected".into(), GREEN),
        Link::Away(why) if why.is_empty() => ("Not connected".into(), GOLD),
        Link::Away(why) => (why.clone(), GOLD),
    }
}

impl Booths {
    pub fn new(folder: &Path) -> Self {
        // Tests stay inside this computer.
        let net = Net::new(folder, cfg!(test));
        let config = net.config();
        let port = if config.port == 0 { String::new() } else { config.port.to_string() };
        Self {
            net,
            open: false,
            name: config.name,
            port,
            address: String::new(),
            wrong: None,
            guest: None,
            cue: Default::default(),
        }
    }

    fn leads(&self) -> bool {
        let config = self.net.config();
        config.on && config.role == Role::Hostmaster
    }

    /// Booths that can be given to somebody.
    pub fn paired(&self) -> Vec<Booth> {
        if self.leads() { self.net.booths().into_iter().filter(|b| b.paired).collect() } else { Vec::new() }
    }

    /// Before the teleprompter is brought up to date: it shows the script of the hostmaster as long as there is one.
    pub fn take(&mut self, prompter: &mut Prompter, own: &prompter::Settings) {
        let part = self.net.part();
        let cue = part.as_ref().map(|p| p.desk.cue.chars().take(60).collect::<String>()).unwrap_or_default();
        if cue != self.cue.0 {
            self.cue = (cue, Some(Instant::now()));
        }
        prompter.take_cue(0, self.cue());
        let part = part.filter(|p| p.desk.script.is_some());
        let had = self.guest.is_some();
        self.guest = part.map(|Part { desk, .. }| {
            let screen = own.people.first().map(|p| p.screen.clone()).filter(|s| !s.is_empty());
            let screen = screen.filter(|s| !s.starts_with(prompter::BOOTH)).unwrap_or_else(|| prompter::WINDOW.into());
            let (size, mirror) = (desk.size.clamp(2.5, 12.0), desk.mirror);
            // No person of our own has this number, so their place in their script is kept apart.
            let me = Person { id: 0, name: desk.person, screen, size, mirror };
            prompter::Settings { speed: desk.speed.clamp(60.0, 240.0), along: false, people: vec![me] }
        });
        if had != self.guest.is_some() {
            prompter.on = !had;
        }
    }

    /// What the hostmaster wants us to see right now.
    pub fn cue(&self) -> Option<&str> {
        let fresh = self.cue.1.is_some_and(|since| since.elapsed().as_secs() < 30);
        Some(self.cue.0.as_str()).filter(|cue| fresh && !cue.is_empty())
    }

    /// What we read for the hostmaster, and whether they are on air.
    pub fn reading(&self) -> Option<(Reading, bool, bool)> {
        let desk = self.guest.as_ref().and(self.net.part())?.desk;
        Some((Reading { script: desk.script.unwrap_or_default(), me: desk.person, all: desk.all }, desk.on_air, desk.test))
    }

    /// Afterwards: the clock of the hostmaster counts, and as the hostmaster we give ours to the others.
    pub fn give(
        &self,
        prompter: &Prompter,
        settings: &prompter::Settings,
        readings: &[Reading],
        show: (&str, &str),
        on_air: bool,
        together: &Together,
    ) {
        if self.guest.is_some() {
            if let Some(part) = self.net.part() {
                prompter.follow(part.roll.now(), part.roll.run);
            }
            return;
        }
        if !self.leads() {
            return;
        }
        let all: Vec<String> = settings.people.iter().map(|p| p.name.clone()).collect();
        let desks = settings.people.iter().enumerate().filter_map(|(i, person)| {
            let (at, run) = prompter.clock(i).unwrap_or_default();
            let mut desk = Desk {
                show: show.0.to_owned(),
                episode: show.1.to_owned(),
                person: person.name.clone(),
                script: readings.get(i).filter(|_| prompter.on).map(|r| r.script.clone()),
                all: all.clone(),
                speed: settings.speed,
                size: person.size,
                mirror: person.mirror,
                on_air,
                test: prompter.names,
                cue: prompter.cue_for(person.id).unwrap_or_default().to_owned(),
                ..Desk::default()
            };
            together.orders(&mut desk);
            Some((person.booth()?.to_owned(), desk, Roll::new(at, run)))
        });
        self.net.share(desks.collect());
    }

    pub fn show(&mut self, ui: &mut Ui, settings: &mut prompter::Settings) {
        self.compare(ui);
        if !self.open {
            return;
        }
        let modal = Modal::new(Id::unique("booths")).show(ui.ctx(), |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 40.0).min(460.0));
            parts::heading(ui, "PodCasterNet");
            dim(
                ui,
                "Several PodBooths do one show. The hostmaster runs it, and everyone else gets their script on their own screen.",
            );
            self.controls(ui, settings);
            if ui.button("Done").clicked() {
                self.open = false;
            }
        });
        // Not while the number lies above it.
        if modal.should_close() && self.net.pairing().is_none() {
            self.open = false;
        }
    }

    fn controls(&mut self, ui: &mut Ui, settings: &mut prompter::Settings) {
        let config = self.net.config();
        let mut on = config.on;
        let about =
            "Others in your network then see the name of this PodBooth. Your system may ask whether it may accept connections.";
        if ui.checkbox(&mut on, "PodCasterNet on").on_hover_text(about).changed() {
            self.net.set(|c| c.on = on);
            self.port = self.net.config().port.to_string();
        }
        let typed = parts::field(ui, "Name of this PodBooth", "Studio, or Alex's laptop", &mut self.name);
        if self.name.chars().count() > LONGEST {
            self.name = self.name.chars().take(LONGEST).collect();
        }
        if typed.lost_focus() && self.name != config.name {
            let name = self.name.clone();
            self.net.set(|c| c.name = name);
            self.name = self.net.config().name;
        }
        ui.horizontal(|ui| {
            for (role, word, about) in [
                (Role::Hostmaster, "I am the hostmaster", "Finds the others and runs the show. Only one in a show."),
                (Role::Cohost, "I am a co-host", "Waits for the hostmaster."),
            ] {
                if ui.radio(config.role == role, word).on_hover_text(about).clicked() && config.role != role {
                    self.net.set(|c| c.role = role);
                }
            }
        });
        if let Some(problem) = self.net.problem.clone() {
            ui.label(RichText::new(problem).color(RED_TEXT));
            if ui.button("Look for another port").clicked() {
                self.net.set(|c| c.port = 0);
                self.port = self.net.config().port.to_string();
            }
        }
        if self.net.port().is_none() {
            return;
        }
        ui.separator();
        match config.role {
            Role::Hostmaster => self.others(ui, settings),
            Role::Cohost => self.waiting(ui),
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Port");
            let edit = ui.add(TextEdit::singleline(&mut self.port).desired_width(60.0).margin(vec2(7.0, 4.0)));
            edit.widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, "Port"));
            dim(ui, format!("Found by itself, {} to {}", PORTS.start(), PORTS.end()));
            if edit.lost_focus() && self.port != config.port.to_string() {
                match self.port.trim().parse::<u16>() {
                    Ok(port) if port >= 1024 => self.net.set(|c| c.port = port),
                    _ => self.port = config.port.to_string(),
                }
            }
        });
    }

    fn waiting(&mut self, ui: &mut Ui) {
        match (self.net.hostmaster(), self.net.part()) {
            (_, Some(part)) => {
                let who = format!("You are {} in {}", part.desk.person, part.desk.show);
                ui.label(RichText::new(who).font(theme::heavy(theme::BODY)).color(GREEN));
                if part.lost {
                    let text = format!(
                        "The connection to {} is lost. Your script goes on, and it comes back by itself.",
                        part.hostmaster
                    );
                    ui.label(RichText::new(text).color(GOLD));
                    if ui.button("Leave the show").clicked() {
                        self.net.leave();
                    }
                } else {
                    dim(ui, format!("{} runs the show.", part.hostmaster));
                }
            }
            (Some(host), None) => {
                ui.label(RichText::new(format!("Connected with {host}")).color(GREEN));
                dim(ui, "The hostmaster now chooses who you are in the show.");
            }
            (None, None) => {
                ui.label(RichText::new("Waiting for the hostmaster").color(GOLD));
                dim(
                    ui,
                    "On the other computer: open PodCasterNet, choose \"I am the hostmaster\", and pick this PodBooth from the list.",
                );
            }
        }
        self.permission(ui);
        if let (Some(here), Some(port)) = (own_address(), self.net.port()) {
            dim(ui, format!("If it isn't in the list there, type this address: {here}:{port}"));
        }
        for peer in self.net.config().peers {
            ui.horizontal(|ui| {
                ui.label(format!("Knows {}", peer.name));
                self.forget(ui, &peer.id, &peer.name);
            });
        }
    }

    /// Whether the hostmaster may record us. Nobody else can decide that.
    pub fn permission(&mut self, ui: &mut Ui) {
        let mut allowed = self.net.config().allowed;
        let about = "Your microphones, and the cameras that you switched on in Record. It stays on this computer, and the \
                     hostmaster gets a copy of the sound. You can stop it at any time.";
        if ui.checkbox(&mut allowed, "The hostmaster may start and stop my recording").on_hover_text(about).changed() {
            self.net.allow(allowed);
        }
    }

    fn forget(&self, ui: &mut Ui, id: &str, name: &str) {
        let button = ui.button("Forget").on_hover_text("It can only come back by comparing the numbers again");
        button.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("Forget {name}")));
        if button.clicked() {
            self.net.forget(id);
        }
    }

    fn others(&mut self, ui: &mut Ui, settings: &mut prompter::Settings) {
        let booths = self.net.booths();
        ui.horizontal(|ui| {
            ui.label(RichText::new("In your network").font(theme::heavy(theme::BODY)));
            if ui.button("Scan again").clicked() {
                self.net.scan();
            }
            ui.spinner();
        });
        if booths.is_empty() {
            dim(ui, "No other PodBooth yet. Turn on PodCasterNet there too, as a co-host.");
        }
        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
            for booth in &booths {
                ui.push_id(&booth.id, |ui| self.row(ui, booth, settings));
            }
        });
        ui.horizontal(|ui| {
            let hint = RichText::new("192.168.1.20:8001").color(DIM.gamma_multiply(0.7));
            let edit = TextEdit::singleline(&mut self.address).hint_text(hint).desired_width(160.0).margin(vec2(7.0, 4.0));
            ui.add(edit).widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, "Address of a PodBooth"));
            let go = ui.add_enabled(!self.address.trim().is_empty(), egui::Button::new("Connect by address"));
            if go.on_hover_text("For networks where PodBooths can't find each other").clicked() {
                self.wrong = self.net.connect_to(&self.address).err().map(|e| format!("{e:#}"));
            }
        });
        if let Some(wrong) = &self.wrong {
            ui.label(RichText::new(wrong).color(RED_TEXT));
        }
    }

    fn row(&mut self, ui: &mut Ui, booth: &Booth, settings: &mut prompter::Settings) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&booth.name).font(theme::heavy(theme::BODY)));
            let (text, color) = state(&booth.link);
            ui.label(RichText::new(text).color(color));
            if !booth.paired {
                if booth.link == Link::New {
                    let button = ui.button("Connect");
                    button.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("Connect {}", booth.name)));
                    if button.clicked() {
                        self.net.connect(&booth.id);
                    }
                }
                return;
            }
            let screen = format!("{}{}", prompter::BOOTH, booth.id);
            let now = settings.people.iter().position(|p| p.screen == screen);
            let shown = now.map_or("Who sits there?".to_owned(), |i| settings.people[i].name.clone());
            let mut chosen = None;
            let combo = ComboBox::from_id_salt("who").width(130.0).selected_text(shown).show_ui(ui, |ui| {
                for (i, person) in settings.people.iter().enumerate() {
                    if ui.selectable_label(now == Some(i), &person.name).clicked() {
                        chosen = Some(Some(i));
                    }
                }
                if settings.people.len() < prompter::MOST && ui.selectable_label(false, "Someone new").clicked() {
                    chosen = Some(settings.add());
                }
                if now.is_some() && ui.selectable_label(false, "Nobody").clicked() {
                    chosen = Some(None);
                }
            });
            let words = format!("Who sits at {}", booth.name);
            combo.response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, &words));
            if let Some(who) = chosen {
                if let Some(now) = now {
                    settings.people[now].screen.clear();
                }
                if let Some(who) = who {
                    settings.seat(who, &screen);
                }
            }
            self.forget(ui, &booth.id, &booth.name);
        });
    }

    /// Wherever one is at the moment: somebody is waiting at the other booth.
    fn compare(&mut self, ui: &mut Ui) {
        let Some(pairing) = self.net.pairing() else { return };
        Modal::new(Id::unique("pairing")).show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            parts::heading(ui, &format!("Connect with {}?", pairing.name));
            ui.label("Look at the other screen. It has to show the same number:");
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(&pairing.code).font(theme::heavy(44.0)).color(GOLD));
            });
            if pairing.answered {
                ui.horizontal(|ui| {
                    ui.spinner();
                    dim(ui, "Waiting for the other side to confirm");
                    if ui.button("Cancel").clicked() {
                        self.net.answer(false);
                    }
                });
                return;
            }
            dim(ui, "If the numbers differ, or nobody is there, somebody else is trying to get in.");
            ui.horizontal(|ui| {
                if parts::main_button(ui, "Same number", true).clicked() {
                    self.net.answer(true);
                }
                if ui.button("Different, cancel").clicked() {
                    self.net.answer(false);
                }
            });
        });
    }
}
