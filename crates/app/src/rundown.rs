// SPDX-License-Identifier: GPL-3.0-or-later
//! Now the show: its segments with their planned times, the clock that tells how much is left, who is on and who is next, and
//! news that slides into the scripts while everyone reads.

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ComboBox, DragValue, Key, RichText, TextEdit, Ui, WidgetInfo, vec2};
use podbooth_core::{EpisodeInfo, Marker, Segment};
use podbooth_net::Now;

use crate::parts::{self, dim};
use crate::prompter::{Light, Person, Tally};
use crate::state::{Recorder, State};
use crate::theme::{self, DIM, GOLD, GREEN, RED_TEXT};

/// Seconds before the end of a segment that count as "soon".
pub const SOON: f64 = 30.0;
/// So far from the plan is still on time.
const SLACK: f64 = 5.0;

#[derive(Default)]
pub struct Rundown {
    live: Option<Live>,
    news: String,
    /// Who reads the news. `None`: everyone.
    reader: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
struct Live {
    show: Instant,
    segment: Instant,
    at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Times {
    /// Of this segment. Below 0 when it is over its time.
    left: f64,
    /// Of the whole show, as planned.
    rest: f64,
    /// How much later than planned we are. Below 0: earlier.
    late: f64,
}

/// `show` and `segment` are the seconds since each began.
fn times(plan: &[Segment], at: usize, show: f64, segment: f64) -> Times {
    let sum = |part: &[Segment]| part.iter().map(|s| s.seconds).sum::<f64>();
    let planned = plan.get(at).map_or(0.0, |s| s.seconds);
    let (before, after) = (sum(&plan[..at.min(plan.len())]), sum(plan.get(at + 1..).unwrap_or_default()));
    Times { left: planned - segment, rest: (planned - segment).max(0.0) + after, late: show - before - segment.min(planned) }
}

/// As on a clock in the studio: 02:13, or +00:12 when it is over.
pub fn clock(left: f64) -> String {
    if left > -1.0 { parts::time(left.ceil()) } else { format!("+{}", parts::time(-left)) }
}

fn tint(left: f64) -> Color32 {
    match left {
        l if l <= 0.0 => RED_TEXT,
        l if l <= SOON => GOLD,
        _ => GREEN,
    }
}

fn tally(plan: &[Segment], at: usize, person: u32) -> Tally {
    let on = |s: &Segment| s.who.is_none_or(|who| who == person);
    match (plan.get(at), plan.get(at + 1)) {
        (Some(now), _) if on(now) => Tally::On,
        (_, Some(next)) if on(next) => Tally::Next,
        _ => Tally::Off,
    }
}

/// Puts a paragraph behind the one with this number, or before all.
fn slide_in(script: &str, behind: Option<usize>, news: &str) -> String {
    let mut all: Vec<&str> = script.trim().lines().collect();
    all.insert(behind.map_or(0, |b| b + 1).min(all.len()), news);
    all.join("\n")
}

impl State {
    fn plan(&self) -> &[Segment] {
        self.episode().map(|e| e.info.rundown.as_slice()).unwrap_or_default()
    }

    fn live(&self) -> Option<(Live, &Segment)> {
        let live = self.rundown.live?;
        Some((live, self.plan().get(live.at)?))
    }

    /// With the recording, or before it to rehearse.
    pub fn start_rundown(&mut self) {
        let Some(first) = self.plan().first().cloned().filter(|_| !self.cohost()) else { return };
        let now = Instant::now();
        self.rundown.live = Some(Live { show: now, segment: now, at: 0 });
        self.chapter(0.0, first.title);
    }

    pub fn end_rundown(&mut self) {
        self.rundown.live = None;
    }

    /// The next segment, or the one before it again.
    pub fn go_segment(&mut self, forward: bool) {
        let Some((live, _)) = self.live() else { return };
        let at = if forward { live.at + 1 } else { live.at.saturating_sub(1) };
        let Some(title) = self.plan().get(at).map(|s| s.title.clone()).filter(|_| at != live.at) else { return };
        self.rundown.live = Some(Live { at, segment: Instant::now(), ..live });
        if forward {
            self.chapter(self.seconds(), title);
        }
    }

    /// Podcast apps show it, and one finds it in Edit.
    fn chapter(&mut self, at: f64, name: String) {
        if !matches!(self.recorder, Recorder::Recording(_)) || name.trim().is_empty() {
            return;
        }
        let Some(episode) = self.episode.and_then(|i| self.episodes.get_mut(i)) else { return };
        let Some(take) = episode.info.takes.last_mut() else { return };
        take.markers.push(Marker { at, name });
        take.markers.sort_by(|a, b| a.at.total_cmp(&b.at));
        let saved = episode.save();
        self.attempt(saved);
    }

    /// For the PodBooth of somebody else.
    pub fn running(&self, person: u32) -> Option<Now> {
        let (live, segment) = self.live()?;
        let ends = self.booths.net.show_time(live.segment + Duration::from_secs_f64(segment.seconds))?;
        let tally = tally(self.plan(), live.at, person);
        Some(Now { segment: segment.title.clone(), ends, on: tally == Tally::On, next: tally == Tally::Next })
    }

    /// What the screens of our people show about the show. For a co-host, what the hostmaster says.
    pub fn lights(&self) -> Vec<(u32, Light)> {
        if let Some(part) = self.booths.net.part() {
            return self.told(part.desk.running).map(|light| (0, light)).into_iter().collect();
        }
        let Some((live, segment)) = self.live() else { return Vec::new() };
        let until = live.segment + Duration::from_secs_f64(segment.seconds);
        let light = |id: u32| Light { tally: tally(self.plan(), live.at, id), segment: segment.title.clone(), until };
        self.settings.prompter.people.iter().map(|p| (p.id, light(p.id))).collect()
    }

    fn told(&self, running: Option<Now>) -> Option<Light> {
        let running = running?;
        let now = Instant::now();
        let left = (running.ends - self.booths.net.show_time(now)?).clamp(-86_400.0, 86_400.0);
        let way = Duration::from_secs_f64(left.abs());
        let until = if left < 0.0 { now.checked_sub(way)? } else { now + way };
        let tally = if running.on {
            Tally::On
        } else if running.next {
            Tally::Next
        } else {
            Tally::Off
        };
        let segment = running.segment.chars().filter(|c| !c.is_control()).take(80).collect();
        Some(Light { tally, segment, until })
    }

    /// Into every script, right behind the paragraph that is being read.
    pub fn break_news(&mut self) {
        let text = std::mem::take(&mut self.rundown.news).split_whitespace().collect::<Vec<_>>().join(" ");
        let people = &self.settings.prompter.people;
        let reader = self.rundown.reader.and_then(|id| people.iter().find(|p| p.id == id));
        let who = reader.map(|p| p.id);
        let line = reader.map_or_else(|| format!("BREAKING: {text}"), |p| format!("BREAKING, {}: {text}", p.name));
        let Some(info) = self.episode.and_then(|i| self.episodes.get(i)).map(|e| &e.info) else { return };
        if text.is_empty() {
            return;
        }
        let own = |id: u32| info.scripts.get(&id.to_string()).is_some_and(|s| !s.trim().is_empty());
        // Where the first one is who reads this script.
        let place = |of: Option<u32>| {
            let seat = people.iter().position(|p| of.map_or(!own(p.id), |id| id == p.id))?;
            self.prompter.paragraph(seat)
        };
        let script = slide_in(&info.script, place(None), &line);
        let scripts: Vec<_> = people
            .iter()
            .filter(|p| own(p.id))
            .map(|p| (p.id.to_string(), slide_in(&info.scripts[&p.id.to_string()], place(Some(p.id)), &line)))
            .collect();
        let live = self.rundown.live;
        let Some(info) = self.episode.and_then(|i| self.episodes.get_mut(i)).map(|e| &mut e.info) else { return };
        info.script = script;
        info.scripts.extend(scripts);
        if let Some(live) = live.filter(|l| l.at < info.rundown.len()) {
            let title = format!("Breaking: {}", text.chars().take(40).collect::<String>().trim());
            info.rundown.insert(live.at + 1, Segment { title, seconds: 60.0, who });
        }
        self.touch();
        self.tell("The news is in the scripts, behind the paragraph that is being read.", false);
    }

    /// In Record: the clock, and what comes next.
    pub fn show_rundown(&mut self, ui: &mut Ui) {
        if self.booths.net.part().is_some() {
            let Some((_, light)) = self.lights().into_iter().next() else { return };
            ui.horizontal_wrapped(|ui| {
                let (word, color) = light.tally.word().unwrap_or(("", DIM));
                ui.label(RichText::new(word).font(theme::heavy(theme::TITLE)).color(color));
                ui.label(RichText::new(&light.segment).font(theme::heavy(theme::BODY)));
                let left = light.left();
                ui.label(RichText::new(clock(left)).monospace().size(theme::TITLE).color(tint(left)));
            });
            ui.separator();
            return;
        }
        if self.cohost() || (self.plan().is_empty() && !self.prompter.on) {
            return;
        }
        let recording = self.recording();
        if let Some((live, segment)) = self.live() {
            let now = times(self.plan(), live.at, live.show.elapsed().as_secs_f64(), live.segment.elapsed().as_secs_f64());
            let (title, last) = (segment.title.clone(), live.at + 1 >= self.plan().len());
            let name = |s: &Segment| {
                let who = self.settings.prompter.people.iter().find(|p| Some(p.id) == s.who);
                who.map_or(s.title.clone(), |p| format!("{} ({})", s.title, p.name))
            };
            let next = self.plan().get(live.at + 1).map(name);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(clock(now.left)).monospace().size(theme::TITLE * 1.4).color(tint(now.left)))
                    .on_hover_text("Left in this segment");
                ui.label(RichText::new(title).font(theme::heavy(theme::TITLE)));
                if parts::main_button(ui, "Next segment (N)", !last).clicked() {
                    self.go_segment(true);
                }
                if ui.add_enabled(live.at > 0, egui::Button::new("Segment back")).clicked() {
                    self.go_segment(false);
                }
                if !recording && ui.button("Stop the clock").clicked() {
                    self.end_rundown();
                }
            });
            ui.horizontal_wrapped(|ui| {
                dim(ui, next.map_or("This is the last segment".to_owned(), |n| format!("Next: {n}")));
                dim(ui, format!("Show: {} left", parts::time(now.rest.ceil())));
                let (text, color) = match now.late {
                    l if l > SLACK => (format!("{} late", parts::time(l)), RED_TEXT),
                    l if l < -SLACK => (format!("{} early", parts::time(-l)), GOLD),
                    _ => ("On time".to_owned(), GREEN),
                };
                ui.label(RichText::new(text).color(color));
            });
        } else if !self.plan().is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Rundown").font(theme::heavy(theme::BODY)));
                let all: f64 = self.plan().iter().map(|s| s.seconds).sum();
                dim(ui, format!("{} segments, {}. The clock starts with the recording.", self.plan().len(), parts::time(all)));
                if ui.button("Rehearse").on_hover_text("Starts the clock without recording").clicked() {
                    self.start_rundown();
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Breaking news").on_hover_text("Slides into the scripts, behind the paragraph that is being read");
            let hint = RichText::new("What happened").color(DIM.gamma_multiply(0.7));
            let edit = TextEdit::singleline(&mut self.rundown.news).hint_text(hint).desired_width(260.0).margin(vec2(7.0, 4.0));
            let edit = ui.add(edit.char_limit(600));
            edit.widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, "Breaking news"));
            let people = &self.settings.prompter.people;
            let shown = people.iter().find(|p| Some(p.id) == self.rundown.reader).map_or("Everyone", |p| &p.name).to_owned();
            let combo = ComboBox::from_id_salt("news for").width(110.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.rundown.reader, None, "Everyone");
                for p in people {
                    ui.selectable_value(&mut self.rundown.reader, Some(p.id), &p.name);
                }
            });
            combo.response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, "Who reads the news"));
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let ready = !self.rundown.news.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new("Into the scripts")).clicked() || (enter && ready) {
                self.break_news();
            }
        });
        ui.separator();
    }

    /// Place of the segment that is on.
    pub fn segment_now(&self) -> Option<usize> {
        self.live().map(|(live, _)| live.at)
    }

    pub fn rundown_runs(&self) -> bool {
        self.rundown.live.is_some()
    }
}

/// In Plan: the segments of an episode. True if something changed. Nothing moves while the clock runs.
pub fn segments(ui: &mut Ui, people: &[Person], info: &mut EpisodeInfo, runs: bool) -> bool {
    let all: f64 = info.rundown.iter().map(|s| s.seconds).sum();
    let title = if info.rundown.is_empty() { "Rundown".to_owned() } else { format!("Rundown  ·  {}", parts::time(all)) };
    let mut changed = false;
    egui::CollapsingHeader::new(title).id_salt("rundown").show(ui, |ui| {
        dim(ui, "The segments of the show. In Record a clock tells how much time is left, and each one becomes a chapter.");
        let count = info.rundown.len();
        let (mut swap, mut remove) = (None, None);
        for (i, segment) in info.rundown.iter_mut().enumerate() {
            ui.push_id(("segment", i), |ui| {
                ui.horizontal_wrapped(|ui| {
                    let n = i + 1;
                    let hint = RichText::new("Opening").color(DIM.gamma_multiply(0.7));
                    let edit = TextEdit::singleline(&mut segment.title).hint_text(hint).desired_width(170.0);
                    let edit = ui.add(edit.margin(vec2(7.0, 4.0)).char_limit(80));
                    edit.widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, format!("Title of segment {n}")));
                    changed |= edit.changed();
                    let mut minutes = segment.seconds / 60.0;
                    let value = DragValue::new(&mut minutes).range(0.1..=600.0).speed(0.1).max_decimals(1).suffix(" min");
                    let value = ui.add(value);
                    value.widget_info(|| WidgetInfo::labeled(egui::Role::SpinButton, true, format!("Minutes of segment {n}")));
                    if value.changed() {
                        (segment.seconds, changed) = (minutes * 60.0, true);
                    }
                    let shown = people.iter().find(|p| Some(p.id) == segment.who).map_or("Everyone", |p| &p.name);
                    let combo = ComboBox::from_id_salt("leads").width(110.0).selected_text(shown).show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut segment.who, None, "Everyone").changed();
                        for p in people {
                            changed |= ui.selectable_value(&mut segment.who, Some(p.id), &p.name).changed();
                        }
                    });
                    combo
                        .response
                        .widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Who is on in segment {n}")));
                    for (word, able, action) in [("Up", i > 0, 0), ("Down", n < count, 1), ("Remove", true, 2)] {
                        let button = ui.add_enabled(able && !runs, egui::Button::new(word));
                        button.widget_info(|| WidgetInfo::labeled(egui::Role::Button, able, format!("{word} segment {n}")));
                        if button.clicked() {
                            match action {
                                0 => swap = Some(i - 1),
                                1 => swap = Some(i),
                                _ => remove = Some(i),
                            }
                        }
                    }
                });
            });
        }
        if let Some(i) = swap {
            info.rundown.swap(i, i + 1);
        }
        if let Some(i) = remove {
            info.rundown.remove(i);
        }
        changed |= swap.is_some() || remove.is_some();
        if ui.button("Add segment").clicked() {
            info.rundown.push(Segment::default());
            changed = true;
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Vec<Segment> {
        let segment = |title: &str, seconds, who| Segment { title: title.into(), seconds, who };
        vec![segment("Opening", 60.0, None), segment("Guest", 600.0, Some(2)), segment("Goodbye", 120.0, Some(1))]
    }

    #[test]
    fn the_clock_knows_early_and_late() {
        let plan = plan();
        assert_eq!(times(&plan, 0, 20.0, 20.0), Times { left: 40.0, rest: 760.0, late: 0.0 });
        // The opening took 30 seconds longer.
        assert_eq!(times(&plan, 1, 190.0, 100.0), Times { left: 500.0, rest: 620.0, late: 30.0 });
        // Over its time it gets later by the second.
        assert_eq!(times(&plan, 1, 705.0, 615.0), Times { left: -15.0, rest: 120.0, late: 45.0 });
        // The guest had less to say.
        assert_eq!(times(&plan, 2, 400.0, 10.0).late, -270.0);
        assert_eq!(times(&[], 3, 5.0, 5.0).rest, 0.0);
        assert_eq!([clock(133.0), clock(0.4), clock(-12.0)], ["02:13", "00:01", "+00:12"]);
    }

    #[test]
    fn everyone_knows_whether_they_are_on() {
        let plan = plan();
        let all = |at| [1, 2, 3].map(|p| tally(&plan, at, p));
        assert_eq!(all(0), [Tally::On; 3]);
        assert_eq!(all(1), [Tally::Next, Tally::On, Tally::Off]);
        assert_eq!(all(2), [Tally::On, Tally::Off, Tally::Off]);
    }

    #[test]
    fn news_come_behind_what_is_read() {
        assert_eq!(slide_in("\none\ntwo\nthree\n", Some(1), "news"), "one\ntwo\nnews\nthree");
        assert_eq!(slide_in("one\ntwo", None, "news"), "news\none\ntwo");
        assert_eq!(slide_in("one", Some(9), "news"), "one\nnews");
        assert_eq!(slide_in("", None, "news"), "news");
    }
}
