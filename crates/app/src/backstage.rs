// SPDX-License-Identifier: GPL-3.0-or-later
//! What the listeners don't hear: chat between all PodBooths of the show, and cues on the screens of those who read.

use eframe::egui::{self, Color32, ComboBox, Key, RichText, TextEdit, Ui, WidgetInfo, vec2};
use podbooth_net::{LONGEST_MESSAGE, Role};

use crate::booths::Booths;
use crate::cohost::{self, Cohost};
use crate::live::{self, Live};
use crate::parts::dim;
use crate::prompter::{self, Prompter};
use crate::state::Settings;
use crate::theme::{self, DIM, GOLD, GREEN, TEXT};

/// What producers say most.
const CUES: [&str; 6] = ["Stand by", "1 minute", "30 seconds", "Wrap up", "Look at the camera", "Closer to the mic"];

#[derive(Default)]
pub struct Backstage {
    pub open: bool,
    text: String,
    to: Option<String>,
    /// Messages that were on the screen.
    seen: u64,
    focus: bool,
}

impl Backstage {
    /// Messages of others that nobody has looked at yet.
    pub fn unread(&self, booths: &Booths) -> usize {
        let (messages, _, me) = booths.net.chat();
        messages.iter().filter(|m| m.number > self.seen && m.from != me).count()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        booths: &mut Booths,
        live: &mut Live,
        cohost: &Cohost,
        prompter: &mut Prompter,
        settings: &mut Settings,
    ) {
        if booths.net.port().is_none() {
            self.open = false;
        }
        if !self.open {
            return;
        }
        let mut open = true;
        let screen = ui.ctx().content_rect();
        egui::Window::new("Backstage")
            .open(&mut open)
            .collapsible(false)
            .default_size(vec2(330.0, 440.0))
            .min_width(260.0)
            .default_pos(screen.right_bottom() - vec2(366.0, 540.0))
            .constrain_to(screen.shrink(6.0))
            .show(ui.ctx(), |ui| {
                // In a low window it scrolls, so that the chat keeps its place.
                let most = (screen.height() - 290.0).max(130.0);
                egui::ScrollArea::vertical().id_salt("tools").max_height(most).show(ui, |ui| {
                    live::panel(ui, live, booths, settings);
                    if booths.net.config().role == Role::Hostmaster {
                        ui.separator();
                        cues(ui, prompter, &settings.prompter);
                    }
                });
                ui.separator();
                self.chat(ui, booths, cohost);
            });
        self.open = open;
    }

    fn chat(&mut self, ui: &mut Ui, booths: &Booths, cohost: &Cohost) {
        let (messages, drafts, me) = booths.net.chat();
        let people = booths.net.people();
        let name = |id: &str| people.iter().find(|p| p.id == id).map_or("somebody who left", |p| p.name.as_str());
        if messages.last().is_some_and(|m| m.number < self.seen) {
            // Another show, with a log of its own.
            self.seen = 0;
        }
        self.seen = self.seen.max(messages.last().map_or(0, |m| m.number));
        let height = (ui.available_height() - 66.0).max(90.0);
        egui::ScrollArea::vertical().max_height(height).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            if messages.is_empty() && drafts.is_empty() {
                dim(ui, "Listeners never hear or see what is written here.");
            }
            for m in &messages {
                let mine = m.from == me;
                // Who sits there now. The log has the name from back then.
                let from = people.iter().find(|p| p.id == m.from).map_or(&m.name, |p| &p.name);
                let who = match &m.to {
                    Some(to) if mine => format!("You to {}, private", name(to)),
                    Some(_) => format!("{from}, only to you"),
                    None if mine => "You".to_owned(),
                    None => from.clone(),
                };
                let color = match &m.to {
                    Some(_) => GOLD,
                    None if mine => GREEN,
                    None => theme::BLUE,
                };
                line(ui, &who, color, &clock(m.time), &m.text, TEXT);
            }
            for d in &drafts {
                line(ui, "You", DIM, "not sent yet", &d.text, DIM);
            }
            cohost::writes(ui, cohost, &people);
        });
        if self.to.as_ref().is_some_and(|to| people.iter().all(|p| p.id != *to)) {
            self.to = None;
        }
        ui.horizontal(|ui| {
            ui.label("To");
            let shown = self.to.as_deref().map_or("Everyone", name).to_owned();
            let combo = ComboBox::from_id_salt("to").width(150.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.to, None, "Everyone");
                for p in &people {
                    ui.selectable_value(&mut self.to, Some(p.id.clone()), &p.name);
                }
            });
            combo.response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, "Send to"));
            if self.to.is_some() {
                dim(ui, "Private");
            }
        });
        ui.horizontal(|ui| {
            let wide = (ui.available_width() - 66.0).max(100.0);
            let edit =
                TextEdit::singleline(&mut self.text).desired_width(wide).margin(vec2(7.0, 4.0)).char_limit(LONGEST_MESSAGE);
            let edit = ui.add(edit);
            edit.widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, "Message"));
            if std::mem::take(&mut self.focus) {
                edit.request_focus();
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let some = !self.text.trim().is_empty();
            if (ui.add_enabled(some, egui::Button::new("Send")).clicked() || enter) && some {
                booths.net.say(self.to.clone(), &std::mem::take(&mut self.text));
                self.focus = true;
            }
        });
    }
}

fn line(ui: &mut Ui, who: &str, color: Color32, when: &str, text: &str, ink: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(who).font(theme::heavy(theme::BODY)).color(color));
        ui.label(RichText::new(when).size(theme::SMALL).color(DIM));
    });
    ui.add(egui::Label::new(RichText::new(text).color(ink)).wrap());
}

fn clock(seconds: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    jiff::Timestamp::from_second(seconds).map(|t| t.to_zoned_datetime(zone).strftime("%H:%M").to_string()).unwrap_or_default()
}

/// Buttons that put a few words large on the screen of one person, or of all.
pub fn cues(ui: &mut Ui, prompter: &mut Prompter, settings: &prompter::Settings) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Cue").on_hover_text("Large on their teleprompter for a few seconds. Listeners don't notice.");
        let to = prompter.cue_to.and_then(|id| settings.people.iter().find(|p| p.id == id));
        let shown = to.map_or("Everyone", |p| &p.name).to_owned();
        let combo = ComboBox::from_id_salt("cue to").width(110.0).selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut prompter.cue_to, None, "Everyone");
            for p in &settings.people {
                ui.selectable_value(&mut prompter.cue_to, Some(p.id), &p.name);
            }
        });
        combo.response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, "Cue for"));
        for cue in CUES {
            if ui.button(cue).clicked() {
                prompter.cue(settings, cue);
            }
        }
        let edit = TextEdit::singleline(&mut prompter.cue_text).desired_width(110.0).margin(vec2(7.0, 4.0)).char_limit(40);
        let edit = ui.add(edit.hint_text(RichText::new("Your own words").color(DIM.gamma_multiply(0.7))));
        edit.widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, "Your own cue"));
        if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !prompter.cue_text.trim().is_empty() {
            let own = std::mem::take(&mut prompter.cue_text);
            prompter.cue(settings, own.trim());
        }
    });
}

/// In the window of a co-host, whether or not they have a teleprompter open.
pub fn banner(ui: &Ui, cue: &str) {
    let screen = ui.ctx().content_rect();
    egui::Area::new(egui::Id::unique("cue"))
        .anchor(egui::Align2::CENTER_TOP, vec2(0.0, theme::BAR + 26.0))
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::new().fill(GOLD).corner_radius(theme::ROUND).inner_margin(14).show(ui, |ui| {
                ui.set_max_width(screen.width() - 60.0);
                ui.label(RichText::new(cue).font(theme::heavy(30.0)).color(theme::NAVY));
            });
        });
}
