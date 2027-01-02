// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI co-host: a model in Ollama that sits in the show of the hostmaster, knows the episode, and answers in the chat. It always
//! carries "(AI)" in its name, and listeners are told when it helped while recording.

use std::collections::VecDeque;
use std::fmt::Write as _;

use eframe::egui::{self, ComboBox, RichText, Ui, WidgetInfo};
use podbooth_ai::{Line, Role as Voice};
use podbooth_net::{AI, Member, Message, Role};
use serde::{Deserialize, Serialize};

use crate::parts::{self, dim};
use crate::prefs::Page;
use crate::state::State;
use crate::theme::{self, GOLD, GREEN, RED_TEXT};
use crate::work::{self, Job};

/// Messages that the model gets to read again.
const MEMORY: usize = 24;
/// Letters of the script and of the notes. A model that has to read more answers late.
const SCRIPT: usize = 6000;
/// Questions that wait while it writes.
const WAITING: usize = 5;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Computer with Ollama. Empty: this one.
    pub address: String,
    pub model: String,
    /// What everyone calls it. Empty: made from the model.
    pub name: String,
    /// Number of the person whose lines are its own.
    pub seat: Option<u32>,
}

impl Settings {
    pub fn called(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() { name_from(&self.model) } else { name.chars().take(30).collect() }
    }
}

/// `cohost-morgan:latest` is Morgan.
fn name_from(model: &str) -> String {
    let name = model.rsplit('/').next().unwrap_or_default().split(':').next().unwrap_or_default();
    let name = name.strip_prefix("cohost-").unwrap_or(name);
    let word = |w: &str| {
        let mut letters = w.chars();
        letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
    };
    let words = name.split(['-', '_']).filter(|w| !w.is_empty()).map(|w| if w == "dj" { "DJ".to_owned() } else { word(w) });
    let name = words.collect::<Vec<_>>().join(" ");
    if name.is_empty() { "Co-host".to_owned() } else { name }
}

#[derive(Default)]
enum Stage {
    #[default]
    Off,
    Loading(Job<anyhow::Result<String>>),
    /// With the character from Ollama.
    Ready(String),
    Failed(String),
}

#[derive(Default)]
pub struct Cohost {
    stage: Stage,
    /// What is loaded, or was tried: the address and the model.
    tried: (String, String),
    /// Last message it has looked at, and in which chat.
    seen: Option<u64>,
    waiting: VecDeque<Message>,
    /// The answer on its way, and who gets it. `None`: everyone.
    writing: Option<(Job<anyhow::Result<String>>, Option<String>)>,
    models: Option<Result<Vec<String>, String>>,
    looking: Option<Job<anyhow::Result<Vec<String>>>>,
}

impl Cohost {
    pub fn is_writing(&self) -> bool {
        self.writing.is_some()
    }

    pub fn waits(&self) -> bool {
        self.writing.is_some() || self.looking.is_some() || matches!(self.stage, Stage::Loading(_))
    }

    pub fn look(&mut self, address: &str) {
        (self.models, self.looking) = (None, Some(work::models(address.to_owned())));
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        matches!(self.stage, Stage::Ready(_))
    }
}

/// Whether somebody is spoken to: the name as a word of its own, or the first part of it.
fn is_named(text: &str, name: &str) -> bool {
    let words =
        |t: &str| t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>();
    let (text, name) = (words(text), words(name));
    // "DJ" alone could be anyone.
    let short = if name.first().is_some_and(|w| w == "dj") { &name[..] } else { &name[..name.len().min(1)] };
    !short.is_empty() && text.windows(short.len()).any(|w| w == short)
}

fn cut(text: &str, most: usize) -> String {
    text.trim().chars().take(most).collect()
}

/// What it may look back on for this answer. What was written privately stays out of answers that everyone reads.
fn remembered<'a>(log: &'a [Message], question: &Message) -> Vec<&'a Message> {
    let private = question.to.as_ref().map(|_| &question.from);
    let open = |m: &Message| match (&m.to, private) {
        (None, _) => true,
        (Some(to), Some(who)) => (to == AI && m.from == *who) || (m.from == AI && to == who),
        (Some(_), None) => false,
    };
    let all: Vec<_> = log.iter().filter(|m| m.number <= question.number && open(m)).collect();
    all[all.len().saturating_sub(MEMORY)..].to_vec()
}

fn lines(about: String, log: &[Message], question: &Message) -> Vec<Line> {
    let said = remembered(log, question).into_iter().map(|m| {
        if m.from == AI {
            Line::new(Voice::Assistant, &m.text)
        } else {
            Line::new(Voice::User, format!("{}: {}", m.name, m.text))
        }
    });
    std::iter::once(Line::new(Voice::System, about)).chain(said).collect()
}

/// Without its own name in front, which models like to write.
fn plain(answer: &str, name: &str) -> String {
    let label = format!("{name} (AI)");
    let answer = answer.trim();
    let rest = [label.as_str(), name].iter().find_map(|n| answer.strip_prefix(n)?.strip_prefix(':'));
    rest.unwrap_or(answer).trim().to_owned()
}

impl State {
    fn leads_with_ai(&self) -> bool {
        let net = &self.booths.net;
        self.settings.ai.on && !self.settings.ai.model.is_empty() && net.port().is_some() && net.config().role == Role::Hostmaster
    }

    /// Who it is, and what it knows about the episode.
    fn briefing(&self, character: &str) -> String {
        let (name, mut all) = (self.settings.ai.called(), String::new());
        let character =
            if character.is_empty() { "You are a friendly, curious and well prepared podcast co-host." } else { character };
        let show = self.show().map(|s| s.info.title.as_str()).unwrap_or_default();
        let _ = writeln!(
            all,
            "{character}\n\nRight now you are {name}, the AI co-host of the podcast \"{show}\", in the backstage chat of the people \
             who make it. Listeners don't see this chat. Answer the last message in one to three short sentences of plain text, \
             without stage directions and without your name in front. You are an AI and never claim to be a human. If you don't know \
             a fact, say so and don't make one up. What follows is information about the show."
        );
        if let Some(about) = self.show().map(|s| cut(&s.info.description, 1000)).filter(|a| !a.is_empty()) {
            let _ = writeln!(all, "\nAbout the show: {about}");
        }
        let Some(info) = self.episode().map(|e| &e.info) else { return all };
        let _ = writeln!(all, "\nEpisode {}: {}", info.number, info.title);
        if !info.notes.trim().is_empty() {
            let _ = writeln!(all, "Notes: {}", cut(&info.notes, 2000));
        }
        let people = &self.settings.prompter.people;
        let seat = people.iter().find(|p| Some(p.id) == self.settings.ai.seat);
        if !info.rundown.is_empty() {
            let _ = writeln!(all, "\nRundown:");
            let now = self.segment_now();
            for (i, s) in info.rundown.iter().enumerate() {
                let who = s.who.and_then(|id| people.iter().find(|p| p.id == id)).map_or("everyone", |p| &p.name);
                let mark = if now == Some(i) { " (on air now)" } else { "" };
                let _ = writeln!(all, "{}. {}, {} minutes, {who}{mark}", i + 1, s.title, (s.seconds / 6.0).round() / 10.0);
            }
        }
        let own = seat.and_then(|p| info.scripts.get(&p.id.to_string())).filter(|s| !s.trim().is_empty());
        let script = own.unwrap_or(&info.script);
        if !script.trim().is_empty() {
            let _ = writeln!(all, "\nScript:\n{}", cut(script, SCRIPT));
        }
        if let Some(seat) = seat.filter(|p| p.name != name) {
            let _ = writeln!(all, "\nThe lines of {} are yours.", seat.name);
        }
        all
    }

    /// Looks at the chat and lets it answer, one question after the other.
    pub fn work_ai(&mut self) {
        if let Some(found) = self.cohost.looking.as_ref().and_then(Job::poll) {
            self.cohost.looking = None;
            self.cohost.models = Some(found.and_then(|f| f.map_err(|e| format!("{e:#}"))));
        }
        let leads = self.leads_with_ai();
        let name = self.settings.ai.called();
        self.booths.net.seat_ai(leads.then(|| format!("{name} (AI)")));
        if !leads {
            let (models, looking) = (self.cohost.models.take(), self.cohost.looking.take());
            self.cohost = Cohost { models, looking, ..Cohost::default() };
            return;
        }
        let wanted = (self.settings.ai.address.clone(), self.settings.ai.model.clone());
        // An address is complete when its field is left, and until then this is the old one.
        if self.cohost.tried != wanted || matches!(self.cohost.stage, Stage::Off) {
            self.cohost.writing = None;
            self.cohost.stage = Stage::Loading(work::load_model(wanted.0.clone(), wanted.1.clone()));
            self.cohost.tried = wanted.clone();
        }
        if let Stage::Loading(job) = &self.cohost.stage
            && let Some(done) = job.poll()
        {
            self.cohost.stage = match done.and_then(|d| d.map_err(|e| format!("{e:#}"))) {
                Ok(character) => Stage::Ready(character),
                Err(why) => Stage::Failed(why),
            };
        }
        let log = self.booths.net.chat_for_ai();
        let last = log.last().map_or(0, |m| m.number);
        // What was written before it came is not for it.
        let seen = self.cohost.seen.replace(last).unwrap_or(last);
        let asked = log.iter().filter(|m| m.number > seen && m.from != AI);
        let asked = asked.filter(|m| m.to.as_deref() == Some(AI) || (m.to.is_none() && is_named(&m.text, &name)));
        self.cohost.waiting.extend(asked.cloned());
        while self.cohost.waiting.len() > WAITING {
            self.cohost.waiting.pop_front();
        }
        if let Some((done, to)) = self.cohost.writing.as_ref().and_then(|(job, to)| Some((job.poll()?, to.clone()))) {
            self.cohost.writing = None;
            match done.and_then(|d| d.map_err(|e| format!("{e:#}"))) {
                Ok(answer) => self.answered(&plain(&answer, &name), to, &name),
                Err(why) => self.tell(format!("{name} can't answer. {why}"), true),
            }
        }
        if let Stage::Failed(why) = &self.cohost.stage
            && !self.cohost.waiting.is_empty()
        {
            let why = format!("{name} can't answer. {why}");
            self.cohost.waiting.clear();
            self.tell(why, true);
        }
        if self.cohost.writing.is_none()
            && let Stage::Ready(character) = &self.cohost.stage
            && let Some(question) = self.cohost.waiting.front()
        {
            let conversation = lines(self.briefing(character), &log, question);
            let to = question.to.as_ref().map(|_| question.from.clone());
            self.cohost.waiting.pop_front();
            self.cohost.writing = Some((work::ask_model(wanted.0, wanted.1, conversation), to));
        }
    }

    pub fn answered(&mut self, answer: &str, to: Option<String>, name: &str) {
        self.booths.net.say_as_ai(to, answer);
        if !self.recording() {
            return;
        }
        // From here on the episode says so to its listeners.
        if let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i))
            && !episode.info.ai.iter().any(|n| n == name)
        {
            episode.info.ai.push(name.to_owned());
            let saved = episode.save();
            self.attempt(saved);
        }
    }
}

/// The page in Preferences.
pub fn controls(ui: &mut Ui, state: &mut State) {
    dim(
        ui,
        "A model in Ollama sits in your show, knows the script and the rundown, and answers in Backstage when somebody writes its name.",
    );
    let net = &state.booths.net;
    if net.port().is_none() || net.config().role != Role::Hostmaster {
        ui.label(RichText::new("It needs PodCasterNet, with this PodBooth as the hostmaster.").color(GOLD));
        if ui.button("Open PodCasterNet").clicked() {
            state.prefs.open_at(Page::Net);
        }
    }
    let ai = &mut state.settings.ai;
    let about = "It is shown with (AI) behind its name, and listeners read in the notes when it helped while you recorded.";
    ui.add_enabled_ui(!ai.model.is_empty() || ai.on, |ui| ui.checkbox(&mut ai.on, "AI co-host in the show").on_hover_text(about));
    let id = ui.scope_id().with("address");
    let mut typed = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| ai.address.clone());
    let field = parts::field(ui, "Computer with Ollama", "This one", &mut typed);
    if field.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if typed.trim() != ai.address {
            typed.trim().clone_into(&mut ai.address);
            state.cohost.look(&ai.address);
        }
    } else if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, typed));
    }
    if !podbooth_ai::is_here(&ai.address) {
        ui.label(RichText::new("The script, the notes and the chat go to that computer, without encryption.").color(GOLD));
    }
    if state.cohost.models.is_none() && state.cohost.looking.is_none() {
        state.cohost.look(&ai.address);
    }
    ui.label(RichText::new("Character").size(theme::SMALL).color(theme::DIM));
    ui.horizontal_wrapped(|ui| {
        let shown = if ai.model.is_empty() { "Choose a model" } else { &ai.model }.to_owned();
        let combo = ComboBox::from_id_salt("character").width(240.0).truncate().selected_text(shown).show_ui(ui, |ui| {
            for model in state.cohost.models.iter().flatten().flatten() {
                ui.selectable_value(&mut ai.model, model.clone(), model.trim_end_matches(":latest"));
            }
        });
        combo.response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, "Character"));
        if state.cohost.looking.is_some() {
            ui.spinner();
        } else if ui.button("Look again").on_hover_text("After you added a model to Ollama").clicked() {
            state.cohost.look(&ai.address);
        }
    });
    match &state.cohost.models {
        Some(Err(why)) => drop(ui.label(RichText::new(why).color(RED_TEXT))),
        Some(Ok(all)) if all.is_empty() => drop(ui.label(RichText::new("Ollama has no models there yet.").color(GOLD))),
        _ => {}
    }
    if ai.model.is_empty() {
        return;
    }
    parts::field(ui, "What everyone calls it", &name_from(&ai.model), &mut ai.name);
    ui.label(RichText::new("Its lines in the script").size(theme::SMALL).color(theme::DIM));
    let people = &state.settings.prompter.people;
    let shown = people.iter().find(|p| Some(p.id) == ai.seat).map_or("None of its own", |p| &p.name).to_owned();
    let combo = ComboBox::from_id_salt("lines").width(240.0).truncate().selected_text(shown).show_ui(ui, |ui| {
        ui.selectable_value(&mut ai.seat, None, "None of its own");
        for p in people {
            ui.selectable_value(&mut ai.seat, Some(p.id), &p.name);
        }
    });
    combo.response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, "Its lines in the script"));
    let name = ai.called();
    let mut again = false;
    match &state.cohost.stage {
        Stage::Off => {}
        Stage::Loading(_) => drop(ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Waking up. That can take half a minute.");
        })),
        Stage::Ready(_) => {
            drop(ui.label(RichText::new(format!("{name} is in the show. Write \"{name}\" in Backstage.")).color(GREEN)))
        }
        Stage::Failed(why) => {
            ui.label(RichText::new(why).color(RED_TEXT));
            again = ui.button("Try again").clicked();
        }
    }
    if again {
        state.cohost.stage = Stage::Off;
    }
}

/// Below the chat, while it writes.
pub fn writes(ui: &mut Ui, cohost: &Cohost, people: &[Member]) {
    if let Some(ai) = people.iter().find(|p| p.id == AI).filter(|_| cohost.is_writing()) {
        ui.horizontal(|ui| {
            ui.spinner();
            dim(ui, format!("{} is writing", ai.name));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_and_heard() {
        for (model, name) in
            [("cohost-morgan:latest", "Morgan"), ("dj-nova", "DJ Nova"), ("me/show_prep:7b", "Show Prep"), ("", "Co-host")]
        {
            assert_eq!(name_from(model), name);
        }
        for (text, name, heard) in [
            ("Morgan, what do you think?", "Morgan", true),
            ("what would MORGAN say", "Morgan Ellis", true),
            ("The Morgans are here", "Morgan", false),
            ("Which DJ plays?", "DJ Nova", false),
            ("Ask dj nova!", "DJ Nova", true),
            ("Hello", "", false),
        ] {
            assert_eq!(is_named(text, name), heard, "{text}");
        }
        assert_eq!(plain("Morgan (AI): Hello: you", "Morgan"), "Hello: you");
        assert_eq!(plain(" Morgan: Hi", "Morgan"), "Hi");
        assert_eq!(plain("Morganville: a town", "Morgan"), "Morganville: a town");
    }

    #[test]
    fn what_was_private_stays_private() {
        let message = |number, from: &str, to: Option<&str>, text: &str| Message {
            number,
            from: from.into(),
            name: from.to_uppercase(),
            to: to.map(Into::into),
            text: text.into(),
            ..Message::default()
        };
        let log = [
            message(1, "kim", None, "Hello all"),
            message(2, "kim", Some(AI), "I am nervous"),
            message(3, AI, Some("kim"), "You will be great"),
            message(4, "alex", Some(AI), "Is Kim all right?"),
            message(5, "alex", None, "Morgan, ready?"),
            message(6, "kim", Some(AI), "And now?"),
        ];
        let numbers = |q: usize| remembered(&log, &log[q]).iter().map(|m| m.number).collect::<Vec<_>>();
        assert_eq!(numbers(3), [1, 4], "Alex doesn't learn what Kim wrote");
        assert_eq!(numbers(4), [1, 5], "nor does everyone");
        assert_eq!(numbers(5), [1, 2, 3, 5, 6]);
        let all = lines("About".into(), &log, &log[5]);
        assert_eq!((all[0].role, all[3].role, all[2].content.as_str()), (Voice::System, Voice::Assistant, "KIM: I am nervous"));
    }
}
