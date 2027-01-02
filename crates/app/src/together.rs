// SPDX-License-Identifier: GPL-3.0-or-later
//! One recording on several PodBooths: the hostmaster starts and stops them all, everyone records at home in full quality, and
//! afterwards the recordings come to the hostmaster and are lined up there.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui::{Color32, RichText, Ui};
use podbooth_audio::Input;
use podbooth_codecs::Place;
use podbooth_core::{Joint, Show, ShowInfo, Take, Track, Voice};
use podbooth_net::{Booth, Desk, Link, Net, Offer, Ready, Role, Shelf};

use crate::parts::dim;
use crate::state::{Recorder, Room, State, tracks};
use crate::theme::{self, DIM, GOLD, GREEN, RED_TEXT};
use crate::work::{self, Job};

/// After something went wrong on the way.
const AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Together {
    /// As the hostmaster: the recording that runs, and the last one that we ended.
    runs: Option<String>,
    ended: Option<String>,
    /// As a co-host: the last recording that we joined, and why we can't join the next one.
    joined: Option<String>,
    trouble: Option<String>,
    /// The take that begins now is theirs.
    asked: bool,
    /// What the hostmaster may fetch. `None` when it has to be looked up again.
    offers: Option<(String, Vec<Offer>)>,
    /// The loudest moment lately.
    loud: Option<(f32, Instant)>,
    coming: Option<Coming>,
    again: Option<Instant>,
}

/// A recording on its way into a take of ours.
struct Coming {
    booth: String,
    offer: Offer,
    /// Who is heard.
    name: String,
    path: PathBuf,
    fitting: Option<(Job<Result<()>>, String)>,
}

/// A name that somebody else has chosen, for a show or an episode of ours.
fn short(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).take(100).collect();
    if text.trim().is_empty() { "PodCasterNet".to_owned() } else { text.trim().to_owned() }
}

/// How loud a microphone is, in a word that doesn't change all the time.
fn level(loud: f32) -> &'static str {
    match loud {
        l if l < 0.001 => "silent",
        l if l < 0.02 => "quiet",
        l if l > 0.95 => "too loud",
        _ => "good",
    }
}

/// Whose recordings of a take are still to come.
pub fn missing(take: &Take) -> Vec<&str> {
    let here = |id: &String| take.tracks.iter().any(|t| t.from.as_ref().is_some_and(|f| f.0 == *id));
    let others = take.joint.iter().flat_map(|j| &j.others);
    others.filter(|(id, _)| !here(id)).map(|(_, name)| name.as_str()).collect()
}

/// Whether a booth can be recorded, in words.
fn readiness(booth: &Booth, runs: Option<&str>) -> (String, Color32) {
    let Some(ready) = booth.ready.as_ref().filter(|_| booth.link == Link::Connected) else {
        return crate::booths::state(&booth.link);
    };
    if runs.is_some() && ready.recording.as_deref() == runs {
        return (format!("Recording  ·  level {}", ready.level), GREEN);
    }
    if !ready.allowed {
        return ("Connected, but you may not start the recording there yet".into(), GOLD);
    }
    if let Some(problem) = &ready.problem {
        return (problem.clone(), if runs.is_some() { RED_TEXT } else { GOLD });
    }
    if runs.is_some() {
        return ("Starting".into(), GOLD);
    }
    let space = ready.hours.map(|h| format!("  ·  room for {h} hours")).unwrap_or_default();
    let good = ready.level == "good" && ready.hours.is_none_or(|h| h > 0);
    let word = if good { "Ready" } else { "Look at this" };
    (format!("{word}  ·  {}  ·  level {}{space}", ready.device, ready.level), if good { GREEN } else { GOLD })
}

impl Together {
    /// What the others have to do now.
    pub fn orders(&self, desk: &mut Desk) {
        (desk.record, desk.stop) = (self.runs.clone(), self.ended.clone());
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }
}

impl State {
    pub fn cohost(&self) -> bool {
        self.booths.net.port().is_some() && self.booths.net.config().role == Role::Cohost
    }

    /// As a co-host: the microphone is on, so that the hostmaster sees whether it works.
    pub fn stands_by(&self) -> bool {
        self.cohost() && self.booths.net.config().allowed && self.booths.net.host().is_some() && self.booths.net.part().is_some()
    }

    /// For a take that begins now.
    pub fn joint(&mut self) -> Option<Joint> {
        if self.cohost() {
            // Only if we were asked to. Otherwise it is a recording of our own.
            let asked = std::mem::take(&mut self.together.asked);
            let recording = self.together.joined.clone().filter(|_| asked)?;
            return Some(Joint { recording, host: self.booths.net.host()?, ..Joint::default() });
        }
        let people = &self.settings.prompter.people;
        let seated = |b: &Booth| people.iter().find(|p| p.booth() == Some(&b.id)).map(|p| p.name.clone());
        let booths: Vec<_> = self.booths.paired().into_iter().filter_map(|b| Some((seated(&b)?, b))).collect();
        if booths.is_empty() {
            return None;
        }
        let recording = Net::name_recording()?;
        self.together.runs = Some(recording.clone());
        let others =
            booths.into_iter().filter(|(_, b)| b.ready.as_ref().is_some_and(|r| r.allowed)).map(|(name, b)| (b.id, name));
        Some(Joint { recording, others: others.collect(), ..Joint::default() })
    }

    /// The take has ended, for whatever reason.
    pub fn joint_done(&mut self, take: u32, moments: Option<(Instant, Instant)>) {
        if let Some(recording) = self.together.runs.take() {
            self.together.ended = Some(recording);
        }
        let times = moments.map(|(a, b)| (self.booths.net.show_time(a), self.booths.net.show_time(b)));
        self.change_joint(take, |joint, seconds| {
            let (began, ended) = times.unwrap_or_default();
            joint.began = began.or((joint.began > 0.0).then_some(joint.began)).unwrap_or(0.0);
            // Without a connection at the end there is only what our device says.
            joint.ended = ended.unwrap_or(if joint.began > 0.0 { joint.began + seconds } else { 0.0 });
        });
        self.together.offers = None;
    }

    fn change_joint(&mut self, take: u32, change: impl FnOnce(&mut Joint, f64)) {
        let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
        let Some(take) = episode.info.takes.iter_mut().find(|t| t.number == take) else { return };
        let seconds = take.seconds();
        let Some(joint) = &mut take.joint else { return };
        change(joint, seconds);
        let saved = episode.save();
        self.attempt(saved);
    }

    pub fn work_together(&mut self) {
        if self.booths.net.port().is_none() {
            return;
        }
        // As soon as it is known, in case we don't get to the end.
        let take = self.episode().and_then(|e| e.info.takes.last()).filter(|t| t.joint.as_ref().is_some_and(|j| j.began == 0.0));
        if let (Recorder::Recording(_), Some(number), Some(at)) =
            (&self.recorder, take.map(|t| t.number), self.input.as_ref().and_then(Input::started))
            && let Some(began) = self.booths.net.show_time(at)
        {
            self.change_joint(number, |joint, _| joint.began = began);
        }
        if self.cohost() {
            self.obey();
            self.report();
        } else {
            self.bring();
        }
    }

    // As a co-host

    /// Which recording of the hostmaster we make right now.
    fn in_joint(&self) -> Option<String> {
        let take = self.episode().filter(|_| self.recording())?.info.takes.last()?;
        take.joint.as_ref().map(|j| j.recording.clone())
    }

    fn obey(&mut self) {
        let Some(part) = self.booths.net.part().filter(|p| !p.lost) else { return };
        let Desk { record, stop, show, episode, .. } = part.desk;
        let now = self.in_joint();
        let runs = matches!(self.recorder, Recorder::Recording(_));
        if runs && now.is_some() && (now == stop || record.as_ref().is_some_and(|r| now.as_ref() != Some(r))) {
            self.toggle_recording();
            return;
        }
        let Some(record) = record.filter(|r| self.booths.net.config().allowed && self.together.joined.as_ref() != Some(r)) else {
            if !self.recording() {
                self.together.trouble = None;
            }
            return;
        };
        if self.recording() {
            self.together.trouble = Some("Records something of its own".into());
            return;
        }
        if self.busy() {
            self.together.trouble = Some("Is still working on another episode".into());
            return;
        }
        if let Err(e) = self.sit_down(&short(&show), &short(&episode)) {
            self.together.trouble = Some(format!("Can't record: {e:#}"));
            return;
        }
        self.room = Room::Record;
        // Until the microphone and the cameras are there.
        self.together.trouble = Some(self.obstacle().unwrap_or("Starting").to_owned());
        if self.obstacle().is_none() {
            (self.together.joined, self.together.asked) = (Some(record), true);
            self.toggle_recording();
            let host = part.hostmaster;
            if matches!(self.recorder, Recorder::Recording(_)) {
                self.tell(format!("{host} started the recording"), false);
            }
        }
    }

    /// Opens the episode of the hostmaster, which is a folder of our own here.
    pub fn sit_down(&mut self, show: &str, episode: &str) -> Result<()> {
        if self.show().is_none_or(|s| s.info.title != show) {
            let i = match self.shows.iter().position(|s| s.info.title == show) {
                Some(i) => i,
                None => {
                    let info = ShowInfo { title: show.to_owned(), ..ShowInfo::default() };
                    self.shows.push(Show::create(&self.library(), info)?);
                    self.shows.len() - 1
                }
            };
            self.open_show(i);
        }
        if self.episode().is_none_or(|e| e.info.title != episode) {
            let i = match self.episodes.iter().position(|e| e.info.title == episode) {
                Some(i) => i,
                None => {
                    let new = self.show().map(|s| s.add_episode(episode)).transpose()?;
                    self.episodes.splice(0..0, new);
                    self.episode = None;
                    0
                }
            };
            self.open_episode(i);
        }
        (self.new_show, self.new_episode) = (None, None);
        Ok(())
    }

    fn report(&mut self) {
        let Some(host) = self.booths.net.host() else {
            self.together.offers = None;
            return;
        };
        if self.together.offers.as_ref().is_none_or(|(h, _)| *h != host) {
            let (offers, shelf) = self.shelf(&host);
            self.booths.net.offer(shelf);
            self.together.offers = Some((host, offers));
        }
        let allowed = self.booths.net.config().allowed;
        let mut ready = Ready { allowed, recording: self.in_joint(), ..Ready::default() };
        ready.offers = self.together.offers.as_ref().map(|o| o.1.clone()).unwrap_or_default();
        if allowed {
            let picked = tracks(self.mics());
            let inputs = picked.iter().flat_map(|(_, inputs)| inputs);
            let now = inputs.filter_map(|i| self.levels.get(*i)).fold(0.0f32, |m, l| m.max(l.held));
            if self.together.loud.is_none_or(|(loud, at)| now >= loud || at.elapsed() > Duration::from_secs(4)) {
                self.together.loud = Some((now, Instant::now()));
            }
            ready.level = level(self.together.loud.map_or(0.0, |l| l.0)).to_owned();
            if let Some(format) = self.format() {
                ready.device = format.device.clone();
                let channels: usize = picked.iter().map(|(_, inputs)| inputs.len()).sum();
                let second = u64::from(format.rate) * 3 * channels.max(1) as u64;
                ready.hours = self.cameras.free(&self.folder.clone()).map(|free| (free / second / 3600).min(99) as u32);
            }
            ready.problem = match &self.recorder {
                _ if self.together.trouble.is_some() => self.together.trouble.clone(),
                Recorder::Recording(_) if ready.recording.is_none() => Some("Records something of its own".into()),
                Recorder::Broken(why) => Some(why.clone()),
                Recorder::Off | Recorder::Opening => Some("Getting the microphone ready".into()),
                Recorder::Ready(_) if picked.is_empty() => Some("No microphone is switched on".into()),
                _ => None,
            };
        }
        self.booths.net.ready(ready);
    }

    /// All that we recorded for this hostmaster, in any show.
    fn shelf(&self, host: &str) -> (Vec<Offer>, Shelf) {
        let (mut offers, mut shelf) = (Vec::new(), BTreeMap::new());
        for episode in self.shows.iter().flat_map(|s| s.episodes().0) {
            for take in episode.info.takes.iter().filter(|t| t.complete) {
                let Some(joint) = take.joint.as_ref().filter(|j| j.host == host && j.began > 0.0) else { continue };
                for track in &take.tracks {
                    let path = episode.folder.join(&track.file);
                    let Ok(file) = std::fs::metadata(&path) else { continue };
                    let (recording, name) = (joint.recording.clone(), track.file.clone());
                    offers.push(Offer {
                        recording: recording.clone(),
                        file: name.clone(),
                        size: file.len(),
                        began: joint.began,
                        ended: joint.ended,
                        hushed: track.voice.hushed.clone(),
                    });
                    shelf.insert((recording, name), path);
                }
            }
        }
        // The newest ones, if there are very many.
        offers.sort_by(|a, b| b.began.total_cmp(&a.began));
        offers.truncate(200);
        (offers, shelf)
    }

    // As the hostmaster

    /// Fetches what is missing in the episodes of this show, one after the other.
    fn bring(&mut self) {
        if let Some(coming) = self.together.coming.take() {
            self.together.coming = self.receive(coming);
            return;
        }
        if self.busy() || self.together.again.is_some_and(|a| a.elapsed() < AGAIN) {
            return;
        }
        for booth in self.booths.paired().into_iter().filter(|b| b.link == Link::Connected) {
            for offer in booth.ready.iter().flat_map(|r| &r.offers) {
                let Some((episode, take)) = self.place_of(&offer.recording) else { continue };
                let key = (booth.id.clone(), offer.file.clone());
                if take.tracks.iter().any(|t| t.from.as_ref() == Some(&key)) {
                    continue;
                }
                let joint = take.joint.as_ref();
                let name = joint.and_then(|j| j.others.get(&booth.id)).unwrap_or(&booth.name).clone();
                let file = podbooth_core::slug(&format!("{} {}", booth.id.get(..8).unwrap_or("booth"), offer.file));
                let path = self.episodes[episode].folder.join(format!("incoming-{}-{file}.part", offer.recording));
                self.booths.net.fetch(&booth.id, offer, path.clone());
                self.together.coming = Some(Coming { booth: booth.id, offer: offer.clone(), name, path, fitting: None });
                return;
            }
        }
    }

    /// The episode and the take that belong to a recording. Only ours, and only when it is complete.
    fn place_of(&self, recording: &str) -> Option<(usize, &Take)> {
        let ours = |t: &&Take| t.complete && t.joint.as_ref().is_some_and(|j| j.host.is_empty() && j.recording == recording);
        self.episodes.iter().enumerate().find_map(|(i, e)| Some((i, e.info.takes.iter().find(ours)?)))
    }

    fn receive(&mut self, mut coming: Coming) -> Option<Coming> {
        // Another show was opened. It goes on where it was when this one is opened again.
        let (i, take) = self.place_of(&coming.offer.recording)?;
        let (take, folder) = (take.clone(), self.episodes[i].folder.clone());
        let Some((job, file)) = &coming.fitting else {
            let fetch = self.booths.net.fetched()?;
            match fetch.result {
                None => return Some(coming),
                Some(Ok(())) => {
                    let joint = take.joint.as_ref()?;
                    let ours = Place { began: joint.began, ended: joint.ended, frames: take.frames, rate: take.rate };
                    let file = self.episodes[i].track_file(&take, &coming.name);
                    let times = (coming.offer.began, coming.offer.ended);
                    coming.fitting = Some((work::line_up(coming.path.clone(), times, folder.join(&file), ours), file));
                    return Some(coming);
                }
                Some(Err(why)) => {
                    // If the connection is gone, that was said already.
                    let connected = self.booths.paired().iter().any(|b| b.id == coming.booth && b.link == Link::Connected);
                    if connected && self.together.again.is_none() {
                        self.tell(
                            format!("The recording of {} can't be fetched: {why}. PodBooth keeps trying.", coming.name),
                            true,
                        );
                    }
                    self.together.again = Some(Instant::now());
                    return None;
                }
            }
        };
        // What plays or is being made from this take has to end first.
        if self.playing() || self.busy() {
            return Some(coming);
        }
        let Some(done) = job.poll() else { return Some(coming) };
        let file = file.clone();
        self.together.again = None;
        // Ours now, or of no use.
        let _ = std::fs::remove_file(&coming.path);
        if let Err(e) = done.map_err(anyhow::Error::msg).and_then(|r| r) {
            self.tell(format!("The recording of {} can't be used: {e:#}", coming.name), true);
            self.together.again = Some(Instant::now());
            return None;
        }
        let shown = self.current().is_some_and(|t| t.number == take.number) && self.episode == Some(i);
        let episode = &mut self.episodes[i];
        let take = episode.info.takes.iter_mut().find(|t| t.number == take.number)?;
        let same = |n: &String| take.tracks.iter().any(|t| t.name == *n);
        let names = std::iter::once(coming.name.clone()).chain((2..).map(|n| format!("{} {n}", coming.name)));
        let name = names.into_iter().find(|n| !same(n)).unwrap_or_default();
        // What they noted, on our clock, and when we muted them.
        let joint = take.joint.clone().unwrap_or_default();
        let later = coming.offer.began - joint.began;
        let mut hushed: Vec<_> = coming.offer.hushed.iter().map(|(a, b)| (a + later, b + later)).collect();
        hushed.extend(joint.muted.get(&coming.booth).into_iter().flatten());
        let from = Some((coming.booth, coming.offer.file));
        take.tracks.push(Track { name, file, voice: Voice { hushed, ..Voice::default() }, from });
        let (number, left) = (take.number, missing(take).len());
        let saved = episode.save();
        if self.attempt(saved).is_some() {
            let rest = if left == 0 { "Everyone is there now." } else { "Others are still to come." };
            self.tell(format!("The recording of {} is in take {number}, lined up. {rest}", coming.name), false);
        }
        if shown {
            self.show_take(Some(number));
        }
        None
    }

    /// Nobody has to be waited for.
    pub fn everyone_is_ready(&self) -> bool {
        let booths = self.booths.paired();
        let mut seated = self.settings.prompter.people.iter().filter_map(|p| p.booth());
        seated.all(|id| {
            let ready = booths.iter().find(|b| b.id == id).and_then(|b| b.ready.as_ref());
            ready.is_some_and(|r| r.allowed && r.problem.is_none())
        })
    }

    /// Who is ready, for the hostmaster, above the teleprompter.
    pub fn everyone(&self, ui: &mut Ui) {
        let booths = self.booths.paired();
        let people = self.settings.prompter.people.iter();
        let seated: Vec<_> =
            people.filter_map(|p| Some((&p.name, booths.iter().find(|b| Some(b.id.as_str()) == p.booth())?))).collect();
        if seated.is_empty() {
            return;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Recording together").font(theme::heavy(theme::BODY)));
            dim(ui, "Record starts and stops everyone. Each PodBooth records its own microphones, and the recordings come here.");
        });
        for (name, booth) in seated {
            ui.horizontal_wrapped(|ui| {
                ui.label(name);
                let (text, color) = readiness(booth, self.together.runs.as_deref());
                ui.label(RichText::new(text).color(color));
            });
        }
        self.arriving(ui);
    }

    /// What is on its way.
    pub fn arriving(&self, ui: &mut Ui) {
        let Some(coming) = &self.together.coming else { return };
        let text = match &coming.fitting {
            Some((job, _)) => format!("Lining up the recording of {}: {:.0} %", coming.name, job.part() * 100.0),
            None => {
                let fetch = self.booths.net.fetched().unwrap_or_default();
                let part = fetch.done as f64 / (fetch.size.max(1)) as f64;
                format!("The recording of {} is on its way: {:.0} %", coming.name, part * 100.0)
            }
        };
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(text).color(GOLD));
        });
    }

    /// For a take without all its voices.
    pub fn still_missing(&self, ui: &mut Ui, take: &Take) {
        self.arriving(ui);
        let names = missing(take);
        if !names.is_empty() {
            let text = format!("Still to come: {}. Their PodBooth has to be open and connected.", names.join(", "));
            ui.label(RichText::new(text).color(DIM));
        }
    }

    pub fn arrives(&self) -> bool {
        self.together.coming.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hostmaster_sees_what_is_wrong() {
        let ready = Ready { allowed: true, device: "Mic".into(), level: "good".into(), hours: Some(9), ..Ready::default() };
        let say = |ready: Ready, runs: Option<&str>| {
            let booth = Booth { id: "a".into(), name: "Laptop".into(), link: Link::Connected, paired: true, ready: Some(ready) };
            readiness(&booth, runs)
        };
        assert_eq!(say(ready.clone(), None), ("Ready  ·  Mic  ·  level good  ·  room for 9 hours".into(), GREEN));
        assert_eq!(say(Ready { level: "silent".into(), ..ready.clone() }, None).1, GOLD);
        assert_eq!(say(Ready { hours: Some(0), ..ready.clone() }, None).1, GOLD);
        assert_eq!(say(Ready { allowed: false, ..ready.clone() }, None).1, GOLD);
        let broken = Ready { problem: Some("No microphone".into()), ..ready.clone() };
        assert_eq!(say(broken, Some("one")), ("No microphone".into(), RED_TEXT));
        assert_eq!(say(Ready { recording: Some("one".into()), ..ready.clone() }, Some("one")).1, GREEN);
        // Still in the recording before.
        assert_eq!(say(Ready { recording: Some("one".into()), ..ready }, Some("two")).0, "Starting");
        assert_eq!([0.0, 0.01, 0.3, 1.0].map(level), ["silent", "quiet", "good", "too loud"]);
        assert_eq!((short(" Friday\n Night "), short("\t")), ("Friday Night".into(), "PodCasterNet".into()));
    }
}
