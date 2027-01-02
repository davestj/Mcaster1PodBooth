// SPDX-License-Identifier: GPL-3.0-or-later
//! Live voice: everyone in the show hears each other on headphones. The hostmaster can say something into one ear, and a cough stays
//! between us. Recordings keep everything; moments that the listeners must not hear are only noted in the take.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{RichText, Ui, vec2};
use podbooth_audio::Ear;
use podbooth_core::{Span, Take};
use podbooth_net::{Role, Voices};
use podbooth_voice::{Heard, Orders, RATE, Talk};

use crate::booths::Booths;
use crate::parts::{self, dim};
use crate::state::{Level, Recorder, Settings, State, tracks};
use crate::theme::{self, GOLD, GREEN};

/// After the headphones could not be opened.
const AGAIN: Duration = Duration::from_secs(5);
/// Of 1. More lost than this is heard.
const BREAKS: f32 = 0.03;

/// Buttons and keys that count only as long as they are held.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Held {
    pub cough: bool,
    pub talk: Option<Talk>,
}

#[derive(Default)]
pub struct Live {
    engine: Option<(Arc<Voices>, podbooth_voice::Live)>,
    ear: Option<Ear>,
    again: Option<Instant>,
    /// Our microphone goes to the engine.
    pub mouth: bool,
    pub keys: Held,
    pub mouse: Held,
    /// The same when the window was last drawn, for the colors of the buttons.
    shown: Held,
    /// By the key of their PodBooth.
    pub muted: BTreeSet<String>,
    /// The hostmaster turned our voice off.
    silenced: bool,
    /// Since when of the running take the listeners don't hear us, or somebody else.
    ours: Option<f64>,
    theirs: BTreeMap<String, f64>,
}

/// Ends what is over and begins what is new. Returns what ended.
fn turn(since: &mut Option<f64>, on: bool, now: f64) -> Option<Span> {
    match (on, *since) {
        (true, None) => *since = Some(now),
        (false, Some(from)) => {
            *since = None;
            return Some((from, now)).filter(|(a, b)| b > a);
        }
        _ => {}
    }
    None
}

/// Our own microphones of a take are not heard there.
fn hush(take: &mut Take, span: Span) {
    take.tracks.iter_mut().filter(|t| t.from.is_none()).for_each(|t| t.voice.hushed.push(span));
}

impl Live {
    pub fn on(&self) -> bool {
        self.engine.is_some()
    }

    /// Before the window is drawn, which finds out anew what the mouse holds.
    pub fn draw(&mut self) {
        self.shown = Held { cough: self.cough(), talk: self.mouse.talk.clone().or(self.keys.talk.clone()) };
        self.mouse = Held::default();
    }

    /// On by itself with loudspeakers, if nobody chose.
    fn removes_echo(&self, chosen: Option<bool>) -> bool {
        chosen.unwrap_or_else(|| self.ear.as_ref().is_some_and(Ear::speakers))
    }

    pub fn has_ear(&self) -> bool {
        self.ear.is_some()
    }

    pub fn close_ear(&mut self) {
        if let Some((_, engine)) = &self.engine {
            engine.set_ear(None);
        }
        self.ear = None;
    }

    /// Opens it again at once, on another device.
    pub fn change_ear(&mut self) {
        self.close_ear();
        self.again = None;
    }

    fn cough(&self) -> bool {
        self.keys.cough || self.mouse.cough
    }

    fn talk(&self, leads: bool) -> Option<&Talk> {
        self.mouse.talk.as_ref().or(self.keys.talk.as_ref()).filter(|_| leads && self.on())
    }

    fn heard(&self) -> BTreeMap<String, Heard> {
        self.engine.as_ref().map(|(_, e)| e.heard()).unwrap_or_default()
    }

    /// For the bar at the top: that our microphone is open to others must never be a surprise.
    pub fn word(&self) -> Option<(&'static str, bool)> {
        if !self.on() {
            return None;
        }
        Some(match () {
            () if self.silenced || self.cough() => ("Mic off", false),
            () if self.heard().values().any(|h| h.private) => ("In your ear", false),
            () => ("Live voice", true),
        })
    }
}

impl State {
    fn leads(&self) -> bool {
        self.booths.net.config().role == Role::Hostmaster
    }

    pub fn work_live(&mut self) {
        let voices = self.booths.net.voices().filter(|v| !v.people().is_empty());
        let same = |old: &Arc<Voices>| voices.as_ref().is_some_and(|new| Arc::ptr_eq(old, new));
        if self.live.engine.as_ref().is_some_and(|(old, _)| !same(old)) {
            self.live.close_ear();
            self.live.engine = None;
        }
        if let (None, Some(voices)) = (&self.live.engine, voices) {
            self.live.engine = Some((voices.clone(), podbooth_voice::Live::start(voices)));
            self.live.mouth = false;
        }
        self.live.silenced = self.cohost() && self.booths.net.part().is_some_and(|p| !p.lost && p.desk.muted);
        if self.live.on() {
            self.speak();
            self.listen_to_others();
        }
        self.note_hushed();
    }

    fn speak(&mut self) {
        let mut picked = 0u64;
        for (_, inputs) in tracks(self.mics()) {
            picked |= inputs.iter().filter_map(|i| 1u64.checked_shl(*i as u32)).fold(0, |all, bit| all | bit);
        }
        let (format, leads) = (self.format().cloned(), self.leads());
        let live = &mut self.live;
        let Some((_, engine)) = &live.engine else { return };
        if let Some(input) = &self.input {
            input.speak(picked);
            if let (false, Some(format)) = (live.mouth, format) {
                engine.set_mouth(Some(input.mouth(&format, RATE)));
                live.mouth = true;
            }
        }
        engine.remove_echo(live.removes_echo(self.settings.remove_echo));
        engine.order(Orders {
            silent: live.silenced || live.cough(),
            talk: live.talk(leads).cloned(),
            muted: if leads { live.muted.clone() } else { BTreeSet::new() },
        });
    }

    fn listen_to_others(&mut self) {
        if self.live.ear.as_ref().is_some_and(Ear::lost) {
            self.live.close_ear();
        }
        let gain = self.settings.others_gain;
        if let Some(ear) = &self.live.ear {
            return ear.set_gain(gain);
        }
        // The microphone first, and then "Hear yourself", see `State::hear`. Without a microphone we still listen.
        let ready = matches!(self.recorder, Recorder::Ready(_) | Recorder::Recording(_) | Recorder::Broken(_));
        let first = !self.settings.hear || self.hearing().is_some() || matches!(self.recorder, Recorder::Broken(_));
        // Tests are silent.
        if !ready || !first || cfg!(test) || self.live.again.is_some_and(|a| a.elapsed() < AGAIN) {
            return;
        }
        match Ear::open(RATE, gain, self.output().as_deref()) {
            Ok(ear) => {
                if let Some((_, engine)) = &self.live.engine {
                    engine.set_ear(Some(ear.whisper()));
                }
                (self.live.ear, self.live.again) = (Some(ear), None);
            }
            Err(e) => {
                if self.live.again.is_none() {
                    self.tell(format!("The others can't be heard: {e:#}"), true);
                }
                self.live.again = Some(Instant::now());
            }
        }
    }

    fn note_hushed(&mut self) {
        if !matches!(self.recorder, Recorder::Recording(_)) {
            return;
        }
        let (now, leads) = (self.seconds(), self.leads());
        let ours = self.live.cough() || self.live.silenced || self.live.talk(leads).is_some();
        let muted = if leads && self.live.on() { self.live.muted.clone() } else { BTreeSet::new() };
        self.hushed_until(now, ours, &muted);
    }

    fn hushed_until(&mut self, now: f64, ours: bool, muted: &BTreeSet<String>) {
        let own = turn(&mut self.live.ours, ours, now);
        let mut others = Vec::new();
        for who in muted {
            self.live.theirs.entry(who.clone()).or_insert(now);
        }
        self.live.theirs.retain(|who, from| {
            let on = muted.contains(who);
            if !on && now > *from {
                others.push((who.clone(), (*from, now)));
            }
            on
        });
        if own.is_none() && others.is_empty() {
            return;
        }
        let take = self.episode.and_then(|i| self.episodes.get_mut(i)).and_then(|e| e.info.takes.last_mut());
        let Some(take) = take else { return };
        if let Some(span) = own {
            hush(take, span);
        }
        if let Some(joint) = &mut take.joint {
            others.into_iter().for_each(|(who, span)| joint.muted.entry(who).or_default().push(span));
        }
        self.touch();
    }

    /// The take has ended after so many seconds, maybe with a button still held.
    pub fn end_hushed(&mut self, seconds: f64) {
        self.hushed_until(seconds, false, &BTreeSet::new());
    }
}

/// Above the chat: who is heard, and the buttons for what the listeners must not hear.
pub fn panel(ui: &mut Ui, live: &mut Live, booths: &mut Booths, settings: &mut Settings) {
    let config = booths.net.config();
    let leads = config.role == Role::Hostmaster;
    let mut on = config.voice;
    let about = "Your microphone goes to everyone in the show who turned this on too, and you hear them. Leave it off if you all sit \
                 in the same room.";
    ui.horizontal(|ui| {
        if ui.checkbox(&mut on, "Live voice").on_hover_text(about).changed() {
            booths.net.set_voice(on);
        }
        if live.on() {
            dim(ui, "Listeners hear only the recordings.");
        }
    });
    if !on {
        return;
    }
    if !live.on() {
        dim(ui, if leads { "Waiting for co-hosts who turn it on too." } else { "Waiting for the hostmaster to turn it on too." });
        return;
    }
    let heard = live.heard();
    let people = booths.net.people();
    for (id, voice) in &heard {
        // For a co-host all voices come together from the hostmaster.
        let name = match people.iter().find(|p| p.id == *id) {
            _ if !leads => "Everyone",
            Some(person) => &person.name,
            None => "Someone",
        };
        ui.push_id(id, |ui| {
            ui.horizontal_wrapped(|ui| {
                let label = eframe::egui::Label::new(RichText::new(name).font(theme::heavy(theme::BODY)));
                ui.add_sized(vec2(74.0, theme::BUTTON), label.truncate());
                let mut level = Level::default();
                level.now = voice.level;
                ui.allocate_ui(vec2(64.0, 12.0), |ui| parts::meter(ui, &level, 12.0));
                if leads {
                    let mut muted = live.muted.contains(id);
                    let about = "Nobody hears them, and the episode leaves it out. Their recording keeps it.";
                    if parts::named_checkbox(ui, &mut muted, "Mute", &format!("Mute {name}")).on_hover_text(about).changed() {
                        if muted {
                            live.muted.insert(id.clone())
                        } else {
                            live.muted.remove(id)
                        };
                    }
                    let talks = live.shown.talk == Some(Talk::One(id.clone()));
                    let about = "Hold it to talk. Only they hear you, and the episode leaves it out.";
                    if parts::hold(ui, "Talk to", &format!("Talk only to {name}"), talks, about) {
                        live.mouse.talk = Some(Talk::One(id.clone()));
                    }
                }
                let (word, color) = match voice {
                    v if !v.there => ("No voice yet", GOLD),
                    v if v.private => ("Only for you", GOLD),
                    v if v.lost > BREAKS => ("Breaks up", GOLD),
                    _ => ("Good", GREEN),
                };
                ui.label(RichText::new(word).size(theme::SMALL).color(color));
            });
        });
    }
    if live.silenced {
        ui.label(RichText::new("The hostmaster turned your microphone off.").color(GOLD));
    }
    ui.horizontal_wrapped(|ui| {
        cough(ui, live);
        if leads {
            let talks = live.shown.talk == Some(Talk::Everyone);
            let about = "Hold it, or the T key, to talk to all co-hosts. The episode leaves it out.";
            if parts::hold(ui, "Talk to all (T)", "Talk to all co-hosts", talks, about) {
                live.mouse.talk = Some(Talk::Everyone);
            }
        }
    });
    hearing(ui, live, settings);
    if live.ear.as_ref().is_some_and(Ear::speakers) {
        let text = "You listen on loudspeakers, so your recording holds the others too. Headphones sound best.";
        ui.label(RichText::new(text).color(GOLD));
    } else {
        dim(ui, "Headphones sound best: a recording also holds what loudspeakers play.");
    }
}

/// How we hear the others, also in Preferences.
pub fn hearing(ui: &mut Ui, live: &Live, settings: &mut Settings) {
    let mut removes = live.removes_echo(settings.remove_echo);
    let about =
        "For loudspeakers: the others don't hear themselves come back. With headphones your voice sounds better without it.";
    if ui.checkbox(&mut removes, "Remove echo").on_hover_text(about).changed() {
        settings.remove_echo = Some(removes);
    }
    parts::slider(ui, "Volume of the others", &mut settings.others_gain, -30.0..=12.0, " dB");
}

/// Also for a recording alone.
pub fn cough(ui: &mut Ui, live: &mut Live) {
    let about = "Hold it, or the C key, while you cough. Nobody hears it, and the episode leaves it out.";
    if parts::hold(ui, "Cough (C)", "Hold to cough", live.shown.cough, about) {
        live.mouse.cough = true;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use podbooth_core::{Joint, ShowInfo};

    /// While a take runs, without a sound device.
    #[test]
    fn what_listeners_must_not_hear_is_noted_in_the_take() {
        let folder = std::env::temp_dir().join(format!("podbooth-live-{}", std::process::id()));
        let mut state = State::new(folder.clone());
        state.shows.push(
            podbooth_core::Show::create(&folder.join("Shows"), ShowInfo { title: "Live".into(), ..ShowInfo::default() }).unwrap(),
        );
        state.open_show(0);
        let episode = state.show().unwrap().add_episode("One").unwrap();
        state.episodes.push(episode);
        state.episode = Some(0);
        let take = |state: &State| state.episodes[0].info.takes[0].clone();
        state.episodes[0].begin_take(48_000, &["Host".into(), "Guest".into()]).unwrap();
        let before = state.episodes[0].recipe(&state.show().unwrap().info, &take(&state));
        state.episodes[0].info.takes[0].joint = Some(Joint::default());
        state.episodes[0].info.takes[0].tracks[1].from = Some(("lee".into(), "a.wav".into()));
        let (nobody, alex) = (BTreeSet::new(), BTreeSet::from(["alex".to_owned()]));
        state.hushed_until(1.0, false, &nobody);
        assert_eq!(state.episodes[0].recipe(&state.show().unwrap().info, &take(&state)), before);
        state.hushed_until(2.0, true, &alex);
        state.hushed_until(2.5, true, &nobody);
        state.hushed_until(3.0, false, &nobody);
        state.hushed_until(8.0, true, &alex);
        // The take ends with the button still held.
        state.end_hushed(9.5);
        let now = take(&state);
        assert_eq!(now.tracks[0].voice.hushed, [(2.0, 3.0), (8.0, 9.5)]);
        assert!(now.tracks[1].voice.hushed.is_empty(), "the track of somebody else");
        assert_eq!(now.joint.as_ref().unwrap().muted["alex"], [(2.0, 2.5), (8.0, 9.5)]);
        // An MP3 from before is outdated now. And it is all still there after a restart.
        assert_ne!(state.episodes[0].recipe(&state.show().unwrap().info, &now), before);
        state.episodes[0].save().unwrap();
        assert_eq!(state.show().unwrap().episodes().0[0].info.takes[0], now);
        drop(state);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_is_held_becomes_a_moment() {
        let mut since = None;
        let all: Vec<_> = [(false, 0.0), (true, 1.0), (true, 2.0), (false, 3.5), (false, 4.0), (true, 5.0), (false, 5.0)]
            .iter()
            .filter_map(|(on, now)| turn(&mut since, *on, *now))
            .collect();
        assert_eq!((all, since), (vec![(1.0, 3.5)], None));
    }
}
