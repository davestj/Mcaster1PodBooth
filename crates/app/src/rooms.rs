// SPDX-License-Identifier: GPL-3.0-or-later
//! The four rooms. Each has one main button and works in all three layouts.

use eframe::egui::{
    Align, Align2, Button, ComboBox, Layout, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use podbooth_core::{EVERYONE, Format, ShowInfo, Take};
use podbooth_publish::Method;

use crate::icons::{self, Icon};
use crate::parts::{self, Touch, dim, field, glass, heading, main_button, within};
use crate::prefs::Page;
use crate::prompter;
use crate::state::{Recorder, Room, State};
use crate::theme::{self, DIM, GAP, GOLD, GREEN, NAVY, RED, RED_TEXT, Size, TEXT};

pub fn plan(ui: &mut Ui, state: &mut State, size: Size, area: Rect) {
    if size == Size::Compact {
        within(ui, "plan", area, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                shows(ui, state);
                ui.add_space(GAP);
                episodes(ui, state);
                ui.add_space(GAP);
                library(ui, state);
            })
        });
        return;
    }
    let left = if size == Size::Wide { 360.0 } else { 284.0 };
    let (a, b) = area.split_left_right_at_x(area.left() + left);
    within(ui, "shows", a.with_max_x(a.right() - GAP), |ui| {
        ScrollArea::vertical().show(ui, |ui| {
            shows(ui, state);
            ui.add_space(GAP);
            library(ui, state);
        })
    });
    within(ui, "episodes", b, |ui| ScrollArea::vertical().show(ui, |ui| episodes(ui, state)));
}

/// A line in a list, with a second one below it.
pub fn row(ui: &mut Ui, title: &str, about: &str, chosen: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW), Sense::click());
    response.widget_info(|| eframe::egui::WidgetInfo::selected(eframe::egui::Role::ListBoxOption, true, chosen, title));
    let paint = ui.painter().with_clip_rect(rect);
    let fill = if chosen { theme::CORP } else { theme::RAISED.gamma_multiply(0.7) };
    let line = if chosen || response.hovered() || response.has_focus() { GOLD } else { theme::EDGE };
    paint.rect(rect, 10, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    let second = if chosen { eframe::egui::Color32::WHITE } else { DIM };
    paint.text(rect.min + vec2(10.0, 5.0), Align2::LEFT_TOP, title, theme::heavy(theme::BODY), TEXT);
    paint.text(rect.min + vec2(10.0, 21.0), Align2::LEFT_TOP, about, eframe::egui::FontId::proportional(theme::SMALL), second);
    response.clicked()
}

fn shows(ui: &mut Ui, state: &mut State) {
    glass(ui, |ui| {
        if let Some(info) = &mut state.new_show {
            ui.horizontal(|ui| {
                ui.add(icons::icon(ui.ctx(), Icon::Show, icons::LARGE));
                heading(ui, if state.shows.is_empty() { "Your first show" } else { "New show" });
            });
            let name = field(ui, "Name of the show", "Friday Night Talk", &mut info.title);
            field(ui, "Who makes it", "Your name", &mut info.author);
            let typed = !info.title.trim().is_empty();
            let enter = name.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
            ui.horizontal(|ui| {
                if main_button(ui, "Create show", typed).clicked() || (enter && typed) {
                    state.create_show();
                } else if !state.shows.is_empty() && ui.button("Cancel").clicked() {
                    state.new_show = None;
                }
            });
            return;
        }
        heading(ui, "Shows");
        let mut open = None;
        for (i, show) in state.shows.iter().enumerate() {
            if row(ui, &show.info.title, &show.info.author, state.show == Some(i)) {
                open = Some(i);
            }
        }
        if let Some(i) = open {
            state.open_show(i);
        }
        if ui.button("New show").clicked() {
            state.new_show = Some(ShowInfo::default());
        }
        let Some(show) = state.show.and_then(|i| state.shows.get_mut(i)) else { return };
        ui.add_space(4.0);
        let mut choose = false;
        ui.horizontal(|ui| {
            parts::cover(ui, state.cover.as_ref(), state.new_cover, 80.0);
            ui.vertical(|ui| {
                let words = if show.info.cover.is_empty() { "Choose a cover" } else { "Change the cover" };
                choose = ui.add_enabled(!state.new_cover, Button::new(words)).clicked();
                dim(ui, "A photo of at least 1400 x 1400. The middle is used.");
            });
        });
        let info = &mut show.info;
        let changed = ui
            .collapsing("About this show", |ui| {
                field(ui, "Name", "", &mut info.title).changed()
                    | field(ui, "Who makes it", "", &mut info.author).changed()
                    | parts::lines(ui, "What it is about", 3, &mut info.description).changed()
                    | field(ui, "Language", "en-us", &mut info.language).changed()
                    | field(ui, "Email for directories (public)", "", &mut info.email).changed()
                    | field(ui, "Website", "https://", &mut info.website).changed()
                    | ui.checkbox(&mut info.explicit, "Explicit content").changed()
            })
            .body_returned
            .unwrap_or(false);
        if changed {
            state.touch();
        }
        if choose && let Some(file) = rfd::FileDialog::new().add_filter("Pictures", &["jpg", "jpeg", "png"]).pick_file() {
            state.choose_cover(file);
        }
    });
}

const ROLES: [&str; 4] = ["Soundboard", "Intro", "Outro", "Background"];

/// Music and jingles of the show.
fn library(ui: &mut Ui, state: &mut State) {
    if state.show.is_none() || state.new_show.is_some() {
        return;
    }
    glass(ui, |ui| {
        heading(ui, "Music and sounds");
        dim(ui, "Intro, outro and background play in every episode, and go down while someone talks.");
        let playing: Vec<bool> =
            state.show().map(|s| s.info.sounds.iter().map(|c| state.heard(&c.file)).collect()).unwrap_or_default();
        let recording = state.recording();
        let (mut press, mut remove, mut changed) = (None, None, false);
        let Some(show) = state.show_mut() else { return };
        let music = &mut show.info.music;
        for (i, clip) in show.info.sounds.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.separator();
                ui.horizontal(|ui| {
                    let on = playing.get(i).copied().unwrap_or(false);
                    let (which, word) = if on { (Icon::Stop, "Stop") } else { (Icon::Play, "Play") };
                    if parts::icon_button(ui, which, icons::SMALL, &format!("{word} {}", clip.name), !recording).clicked() {
                        press = Some(i);
                    }
                    let edit = eframe::egui::TextEdit::singleline(&mut clip.name)
                        .desired_width(ui.available_width() - 58.0)
                        .margin(vec2(7.0, 4.0))
                        .char_limit(60);
                    let label = dim(ui, parts::time(clip.seconds)).on_hover_text("Length");
                    changed |= ui.add(edit).labelled_by(label.id).changed();
                });
                ui.horizontal(|ui| {
                    let mine = [&music.intro, &music.outro, &music.background].iter().position(|f| **f == clip.file);
                    let mut role = mine.map_or(0, |r| r + 1);
                    let combo = ComboBox::from_id_salt("role").width(100.0).selected_text(ROLES[role]).show_ui(ui, |ui| {
                        for (r, name) in ROLES.iter().enumerate() {
                            ui.selectable_value(&mut role, r, *name);
                        }
                    });
                    let words = format!("Use of {}", clip.name);
                    combo.response.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::ComboBox, true, &words));
                    if role != mine.map_or(0, |r| r + 1) {
                        let mut places = [&mut music.intro, &mut music.outro, &mut music.background];
                        places.iter_mut().filter(|f| ***f == clip.file).for_each(|f| f.clear());
                        if let Some(place) = role.checked_sub(1) {
                            places[place].clone_from(&clip.file);
                            // Music below a voice all the time has to be quieter than one that opens a show.
                            if role == 3 && clip.gain == 0.0 {
                                clip.gain = -8.0;
                            }
                        }
                        changed = true;
                    }
                    changed |= parts::volume(ui, &clip.name, &mut clip.gain);
                    let button = ui.button("X").on_hover_text("Take this sound off the list");
                    let name = format!("Remove {}", clip.name);
                    button.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, &name));
                    if button.clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            let clip = show.info.sounds.remove(i);
            for place in [&mut music.intro, &mut music.outro, &mut music.background] {
                if *place == clip.file {
                    place.clear();
                }
            }
            changed = true;
        }
        if !music.intro.is_empty() || !music.outro.is_empty() {
            let mut overlap = music.overlap as f32;
            if parts::slider(ui, "Talk over the music for", &mut overlap, 0.0..=15.0, " s") {
                music.overlap = f64::from(overlap);
                changed = true;
            }
        }
        if changed {
            state.touch();
        }
        if let Some(i) = press {
            state.press(i);
        }
        if let Some(job) = &state.importing {
            parts::progress(ui, job.part(), "Adding sounds");
        } else if ui.button("Add sounds").clicked()
            && let Some(files) = rfd::FileDialog::new()
                .add_filter("Sound", &["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac", "ogg"])
                .pick_files()
        {
            state.add_sounds(files);
        }
    });
}

/// Shows the script on other screens, one for each person, and rolls it.
/// The teleprompter while the hostmaster runs it. Only where it is shown is up to us.
fn guest(ui: &mut Ui, state: &mut State) {
    let Some(part) = state.booths.net.part() else { return };
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut state.prompter.on, "Teleprompter").on_hover_text("Your script, from the hostmaster");
        ui.label(RichText::new(format!("You are {}", part.desk.person)).font(theme::heavy(theme::BODY)).color(GREEN));
        if part.lost {
            ui.label(RichText::new(format!("No connection to {}. Your script goes on.", part.hostmaster)).color(GOLD));
        } else {
            dim(ui, format!("{} runs the script.", part.hostmaster));
        }
        if state.prompter.on {
            dim(ui, format!("{} left", parts::time(state.prompter.left().ceil())));
        }
        let now = state.booths.guest.as_ref().and_then(|g| g.people.first()).map(|p| p.screen.clone()).unwrap_or_default();
        let mut chosen = None;
        let combo = ComboBox::from_id_salt("my screen").width(200.0).selected_text(now.clone()).show_ui(ui, |ui| {
            let names =
                [prompter::WINDOW, prompter::WEB].into_iter().chain(state.prompter.screens.iter().map(|s| s.name.as_str()));
            for name in names {
                if ui.selectable_label(now == name, name).clicked() {
                    chosen = Some(name.to_owned());
                }
            }
        });
        combo.response.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::ComboBox, true, "My screen"));
        if let Some(screen) = chosen {
            state.settings.prompter.seat(0, &screen);
        }
        if ui.button("Other PodBooths").clicked() {
            state.prefs.open_at(Page::Net);
        }
    });
}

/// As a co-host: whether the hostmaster records us.
fn permission(ui: &mut Ui, state: &mut State) {
    if state.booths.net.part().is_none() {
        return;
    }
    ui.separator();
    state.booths.permission(ui);
    if let Some(trouble) = state.together.trouble() {
        ui.label(RichText::new(format!("The hostmaster records, but this PodBooth doesn't: {trouble}")).color(RED_TEXT));
    }
}

fn teleprompter(ui: &mut Ui, state: &mut State) {
    if state.booths.guest.is_some() {
        return guest(ui, state);
    }
    let words = state.readings().iter().any(|r| !r.script.trim().is_empty());
    let booths = state.booths.paired();
    let (settings, prompter) = (&mut state.settings.prompter, &mut state.prompter);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut prompter.on, "Teleprompter").on_hover_text("Shows the script of the episode, which you write in Plan");
        if ui.button("Other PodBooths").on_hover_text("PodCasterNet: everyone reads on their own computer").clicked() {
            state.prefs.open_at(Page::Net);
        }
        if !prompter.on {
            return;
        }
        let run = prompter.running();
        let (which, word) = if run { (Icon::Pause, "Hold the script (Space)") } else { (Icon::Play, "Roll the script (Space)") };
        if parts::icon_button(ui, which, icons::SMALL, word, words).clicked() {
            prompter.play(!run);
        }
        for (word, about, lines) in [("Back", "Four lines up (Page Up)", -4.0), ("Forward", "Four lines down (Page Down)", 4.0)] {
            if ui.button(word).on_hover_text(about).clicked() {
                prompter.step(lines);
            }
        }
        dim(ui, format!("{} left", parts::time(prompter.left().ceil())));
        parts::slider(ui, "Words in a minute", &mut settings.speed, 60.0..=240.0, "");
        ui.checkbox(&mut settings.along, "Rolls with the recording");
        if settings.people.len() > 1 {
            ui.toggle_value(&mut prompter.names, "Show names").on_hover_text("Every screen tells whose it is");
        }
    });
    if !prompter.on {
        return;
    }
    if !words {
        dim(ui, "This episode has no script yet. Write it in Plan.");
    }
    // With PodCasterNet they are backstage, beside the chat.
    if state.booths.net.port().is_none() {
        crate::backstage::cues(ui, prompter, settings);
    }
    let (mut connect, mut leave, mut seat) = (None, None, None);
    let taken: Vec<(String, String)> = settings.people.iter().map(|p| (p.screen.clone(), p.name.clone())).collect();
    let several = settings.people.len() > 1;
    for (i, person) in settings.people.iter_mut().enumerate() {
        ui.push_id(("person", person.id), |ui| {
            ui.horizontal_wrapped(|ui| {
                let edit = eframe::egui::TextEdit::singleline(&mut person.name)
                    .desired_width(100.0)
                    .margin(vec2(7.0, 4.0))
                    .char_limit(30);
                let words = format!("Name of person {}", i + 1);
                ui.add(edit).widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::TextInput, true, &words));
                let booth = person.booth().map(|id| booths.iter().find(|b| b.id == id));
                let shown = match booth {
                    Some(booth) => booth.map_or("Another PodBooth", |b| &b.name),
                    None if person.screen.is_empty() => "No screen yet",
                    None => &person.screen,
                };
                let combo = ComboBox::from_id_salt("screen").width(200.0).selected_text(shown.to_owned()).show_ui(ui, |ui| {
                    let mut choice = |ui: &mut Ui, name: &str, about: String| {
                        if ui.selectable_label(person.screen == name, about).clicked() {
                            seat = Some((i, name.to_owned()));
                        }
                    };
                    for name in [prompter::WINDOW, prompter::WEB] {
                        choice(ui, name, name.to_owned());
                    }
                    for b in &booths {
                        choice(ui, &format!("{}{}", prompter::BOOTH, b.id), format!("PodBooth  ·  {}", b.name));
                    }
                    for s in &prompter.screens {
                        let owner = taken.iter().enumerate().find(|(n, (screen, _))| *n != i && *screen == s.name);
                        let more = match owner {
                            Some((_, (_, who))) => format!("  ·  now {who}"),
                            None if s.here => "  ·  this one".to_owned(),
                            None => String::new(),
                        };
                        choice(ui, &s.name, format!("{}  ·  {} x {}{more}", s.name, s.pixels.0, s.pixels.1));
                    }
                });
                let words = format!("Screen of {}", person.name);
                combo.response.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::ComboBox, true, &words));
                let words = format!("Connect a screen for {}", person.name);
                let button = ui.button("Connect").on_hover_text("A TV over Wi-Fi, a monitor with a cable, a phone or a tablet");
                button.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, &words));
                if button.clicked() {
                    connect = Some(i);
                }
                let value =
                    eframe::egui::DragValue::new(&mut person.size).range(2.5..=12.0).speed(0.05).max_decimals(1).suffix(" %");
                let size = ui.add(value).on_hover_text("Size of the letters. Drag it, or click to type.");
                let words = format!("Size of the letters for {}", person.name);
                size.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::SpinButton, true, &words));
                ui.checkbox(&mut person.mirror, "Mirror").on_hover_text("For a pane of glass in front of the camera");
                if several {
                    let button = ui.button("X").on_hover_text("This person needs no teleprompter");
                    let words = format!("Remove {}", person.name);
                    button.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, &words));
                    if button.clicked() {
                        leave = Some(i);
                    }
                }
                let Some(at) = prompter.seats.get(i) else { return };
                let (text, color) = match &at.web {
                    _ if let Some(booth) = booth => booth
                        .map_or(("PodCasterNet is off, or that PodBooth was forgotten".to_owned(), GOLD), |b| {
                            crate::booths::state(&b.link)
                        }),
                    _ if at.closed => ("Closed".to_owned(), DIM),
                    Some(Ok(web)) if web.viewers() == 0 => ("Not opened yet: Connect shows the code".to_owned(), GOLD),
                    Some(Ok(web)) if web.viewers() == 1 => ("On one device".to_owned(), GREEN),
                    Some(Ok(web)) => (format!("On {} devices", web.viewers()), GREEN),
                    Some(Err(e)) => (e.clone(), RED_TEXT),
                    None if person.screen.is_empty() => ("Choose a screen, or press Connect".to_owned(), GOLD),
                    None if person.screen == prompter::WINDOW => (String::new(), DIM),
                    None if prompter.chosen(person).is_some() => ("Connected".to_owned(), GREEN),
                    None => ("Waiting for this screen".to_owned(), GOLD),
                };
                if at.closed && ui.button("Show again").clicked() {
                    seat = Some((i, person.screen.clone()));
                }
                ui.label(RichText::new(text).color(color));
            });
        });
    }
    if let Some((i, screen)) = seat {
        settings.seat(i, &screen);
        if let Some(at) = prompter.seats.get_mut(i) {
            at.closed = false;
        }
    }
    if let Some(i) = leave {
        settings.people.remove(i);
        if i < prompter.seats.len() {
            prompter.seats.remove(i);
        }
    }
    if settings.people.len() < prompter::MOST && ui.button("Add a person").clicked() {
        settings.add();
    }
    if let Some(i) = connect {
        state.wizard = Some(crate::wizard::Wizard::new(state, i));
    }
}

/// Sounds to play while recording.
fn soundboard(ui: &mut Ui, state: &mut State) {
    let clips = state.show().map(|s| s.info.sounds.clone()).unwrap_or_default();
    if clips.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        dim(ui, "Sounds")
            .on_hover_text("They become part of the take. With loudspeakers the microphones hear them too, so use headphones.");
        for (i, clip) in clips.iter().enumerate() {
            let on = state.heard(&clip.file);
            let words = RichText::new(&clip.name).color(if on { NAVY } else { eframe::egui::Color32::WHITE });
            let button = Button::new(words).fill(if on { GOLD } else { theme::RAISED }).selected(on);
            let button = ui.add(button);
            let button = if i < 12 { button.on_hover_text(format!("F{}", i + 1)) } else { button };
            if button.clicked() {
                state.press(i);
            }
        }
    });
}

fn episodes(ui: &mut Ui, state: &mut State) {
    if state.show.is_none() {
        return;
    }
    glass(ui, |ui| {
        heading(ui, "Episodes");
        if let Some(title) = &mut state.new_episode {
            let name = field(ui, "Title of the new episode", "Pilot", title);
            let typed = !title.trim().is_empty();
            let enter = name.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
            ui.horizontal(|ui| {
                if main_button(ui, "Create episode", typed).clicked() || (enter && typed) {
                    state.create_episode();
                } else if !state.episodes.is_empty() && ui.button("Cancel").clicked() {
                    state.new_episode = None;
                }
            });
        } else if state.episodes.is_empty() {
            dim(ui, "No episodes yet.");
            if main_button(ui, "New episode", true).clicked() {
                state.new_episode = Some(String::new());
            }
        } else if ui.button("New episode").clicked() {
            state.new_episode = Some(String::new());
        }
        let mut open = None;
        let show = state.show.and_then(|i| state.shows.get(i)).map(|s| &s.info);
        for (i, episode) in state.episodes.iter().enumerate() {
            let info = &episode.info;
            let takes = info.takes.len();
            let step = match () {
                () if info.published.is_some() => "Published".to_owned(),
                () if info.takes.iter().any(|t| show.is_some_and(|s| episode.is_made_from(s, t))) => {
                    "Ready to publish".to_owned()
                }
                () if takes > 0 => format!("{takes} {}", if takes == 1 { "take" } else { "takes" }),
                () => "Nothing recorded yet".to_owned(),
            };
            let about = format!("Episode {}  ·  {step}  ·  {}", info.number, info.created.strftime("%B %-d, %Y"));
            if row(ui, &info.title, &about, state.episode == Some(i)) {
                open = Some(i);
            }
        }
        if let Some(i) = open {
            state.open_episode(i);
        }
        let runs = state.rundown_runs();
        let Some(episode) = state.episode.and_then(|i| state.episodes.get_mut(i)) else { return };
        ui.add_space(4.0);
        ui.separator();
        let changed = field(ui, "Title", "", &mut episode.info.title).changed()
            | parts::lines(ui, "Notes for listeners", 5, &mut episode.info.notes).changed()
            | told(ui, &mut episode.info)
            | scripts(ui, &state.settings.prompter.people, &mut episode.info)
            | crate::rundown::segments(ui, &state.settings.prompter.people, &mut episode.info, runs);
        if changed {
            state.touch();
        }
        if state.new_episode.is_none() && main_button(ui, "Go to Record", true).clicked() {
            state.room = Room::Record;
        }
    });
}

/// What listeners read below the notes when an AI helped.
fn told(ui: &mut Ui, info: &mut podbooth_core::EpisodeInfo) -> bool {
    let Some(line) = info.about_ai() else { return false };
    ui.horizontal_wrapped(|ui| {
        dim(ui, format!("Listeners also read: {line}"));
        let wrong = ui
            .button("That's not so")
            .on_hover_text("For example after a test. Directories want to know when AI is part of a show.");
        if wrong.clicked() {
            info.ai.clear();
        }
        wrong.clicked()
    })
    .inner
}

/// The script for everyone, and below it those that only one person reads.
fn scripts(ui: &mut Ui, people: &[prompter::Person], info: &mut podbooth_core::EpisodeInfo) -> bool {
    let mut changed = parts::lines(ui, "Script for the teleprompter", 6, &mut info.script).changed();
    if people.len() < 2 {
        return changed;
    }
    let example = people.get(1).map_or("Person 2", |p| p.name.as_str());
    dim(
        ui,
        format!("Begin a paragraph with a name, as in \"{example}: Good evening\", and it stands out on that person's screen."),
    );
    ui.collapsing("Scripts for one person", |ui| {
        dim(ui, "Who has a script here reads it instead of the one above.");
        for person in people {
            let key = person.id.to_string();
            let mut text = info.scripts.get(&key).cloned().unwrap_or_default();
            if parts::lines(ui, &format!("Only for {}", person.name), 3, &mut text).changed() {
                if text.is_empty() {
                    info.scripts.remove(&key)
                } else {
                    info.scripts.insert(key, text)
                };
                changed = true;
            }
        }
    });
    changed
}

/// The booth and the microphones below or beside it.
fn split(state: &State, size: Size, area: Rect) -> (Rect, Rect) {
    if size == Size::Wide {
        return area.split_left_right_at_x(area.right() - 380.0);
    }
    // As high as what is in it was in the last picture, as long as the timer keeps its place.
    let tall = state.desk.min(area.height() * 0.6).min((area.height() - 180.0).max(area.height() * 0.42));
    area.split_top_bottom_at_y(area.bottom() - tall)
}

/// Where the microphone of the booth stands in Record: middle and height.
pub fn stage(state: &State, size: Size, area: Rect) -> (eframe::egui::Pos2, f32) {
    let (stage, _) = split(state, size, area);
    let height = (stage.height() * 0.92).clamp(120.0, 640.0);
    // To the left, so that the timer has room beside it.
    let x = if stage.width() > 700.0 { stage.left() + stage.width() * 0.29 } else { stage.left() + stage.width() * 0.2 };
    (pos2(x, stage.center().y), height)
}

pub fn record(ui: &mut Ui, state: &mut State, size: Size, area: Rect) {
    let on_air = matches!(state.recorder, Recorder::Recording(_));
    let (stage, desk) = split(state, size, area);
    let from = if stage.width() > 700.0 { 0.5 } else { 0.38 };
    let tall = stage.height().min(250.0);
    let box_ = Rect::from_min_max(
        pos2(stage.left() + stage.width() * from, stage.center().y - tall / 2.0),
        pos2((stage.left() + stage.width() * from + 360.0).min(stage.right()), stage.center().y + tall / 2.0),
    );
    let low = tall < 210.0;
    within(ui, "timer", box_.shrink2(vec2(0.0, if low { 4.0 } else { 8.0 })), |ui| {
        glass(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = if low { 3.0 } else { 8.0 };
                let (word, color) = match &state.recorder {
                    Recorder::Recording(_) => ("REC", RED_TEXT),
                    Recorder::Saving(_) => ("SAVING", GOLD),
                    Recorder::Ready(_) => ("READY", GREEN),
                    Recorder::Broken(_) => ("NO MICROPHONE", RED_TEXT),
                    Recorder::Off | Recorder::Opening => ("ONE MOMENT", DIM),
                };
                let lamp = ui.label(RichText::new(word).font(theme::heavy(theme::BODY)).color(color));
                if on_air {
                    ui.painter().circle_filled(lamp.rect.left_center() - vec2(12.0, 0.0), 5.0, RED);
                }
                let clock = RichText::new(parts::time(state.seconds())).monospace().size(if low { 42.0 } else { 52.0 });
                ui.label(clock.color(TEXT));
                let obstacle = state.obstacle();
                let (which, name) = if on_air { (Icon::Stop, "Stop (R)") } else { (Icon::Record, "Record (R)") };
                let side = if low { icons::LARGE } else { icons::HUGE };
                if parts::icon_button(ui, which, side, name, obstacle.is_none()).clicked() {
                    state.toggle_recording();
                }
                match obstacle {
                    Some(why) => dim(ui, why),
                    None if on_air => {
                        let n = state.markers();
                        let text = if n == 0 { "Set marker (M)".to_owned() } else { format!("Set marker (M)  ·  {n}") };
                        let button = ui.button(text);
                        if button.clicked() {
                            state.add_marker();
                        }
                        button
                    }
                    None => {
                        let title = state.episode().map(|e| e.info.title.clone()).unwrap_or_default();
                        dim(ui, title)
                    }
                };
            })
        })
    });
    let tall = within(ui, "desk", desk, |ui| {
        let desk = ScrollArea::vertical().show(ui, |ui| {
            glass(ui, |ui| {
                state.show_rundown(ui);
                microphones(ui, state, size);
                cameras(ui, state);
                soundboard(ui, state);
                state.everyone(ui);
                permission(ui, state);
                teleprompter(ui, state);
            })
        });
        desk.content_size.y
    });
    if (tall - state.desk).abs() > 0.5 {
        state.desk = tall;
        ui.ctx().request_repaint();
    }
}

fn microphones(ui: &mut Ui, state: &mut State, size: Size) {
    let recording = state.recording();
    ui.horizontal_wrapped(|ui| {
        heading(ui, "Microphones");
        let current = state.format().map(|f| f.device.clone());
        let shown = current.clone().unwrap_or_else(|| "Choose an input".to_owned());
        let mut choice = None;
        ui.add_enabled_ui(!recording, |ui| {
            let combo = ComboBox::from_id_salt("input").width(200.0).selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(state.settings.input.is_none(), "The system's choice").clicked() {
                    choice = Some(None);
                }
                for d in &state.inputs {
                    let count = if d.channels == 1 { "1 input".to_owned() } else { format!("{} inputs", d.channels) };
                    if ui.selectable_label(current.as_ref() == Some(&d.name), format!("{}  ·  {count}", d.name)).clicked() {
                        choice = Some(Some(d.id.clone()));
                    }
                }
            });
            combo
                .response
                .widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::ComboBox, !recording, "Sound input"));
        });
        if let Some(id) = choice {
            state.choose_input(id);
        }
        if let Some(f) = state.format() {
            dim(ui, format!("{} kHz  ·  24 bit", f64::from(f.rate) / 1000.0));
        }
    });
    if state.format().is_none() {
        if let Recorder::Broken(why) = &state.recorder {
            ui.label(RichText::new(why).color(RED_TEXT));
            if ui.button("Try again").clicked() {
                state.choose_input(state.settings.input.clone());
            }
        }
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut state.settings.hear, "Hear yourself")
            .on_hover_text("Plays the microphones on your headphones. With speakers it would howl.");
        if let Some(delay) = state.hearing() {
            parts::slider(ui, "Volume in your headphones", &mut state.settings.hear_gain, -30.0..=12.0, " dB");
            let late = delay > 0.05;
            let more = if late { "  ·  headphones with a cable are faster" } else { "" };
            dim(ui, format!("Delay {:.0} ms{more}", delay * 1000.0));
        }
        if recording {
            crate::live::cough(ui, &mut state.live);
        }
    });
    let levels = state.levels.clone();
    let columns = if size == Size::Regular && levels.len() > 1 { 2 } else { 1 };
    let mics = state.mics();
    let count = mics.len();
    // The second input of a stereo track has no row of its own.
    let mut next = 0;
    let mut rows = Vec::new();
    for (i, mic) in mics.iter_mut().enumerate() {
        if i == next {
            next += mic.inputs(i, count);
            rows.push((i, mic));
        }
    }
    for line in rows.chunks_mut(columns) {
        ui.columns(columns, |uis| {
            for (ui, (i, mic)) in uis.iter_mut().zip(line) {
                let levels = levels.get(*i..*i + mic.inputs(*i, count)).unwrap_or_default();
                let Some(level) = levels.iter().max_by(|a, b| a.held.total_cmp(&b.held)) else { continue };
                ui.horizontal(|ui| {
                    if count > 1 {
                        let name = format!("Record input {}", *i + 1);
                        let check = ui.add_enabled(!recording, eframe::egui::Checkbox::without_text(&mut mic.on));
                        check.widget_info(|| {
                            eframe::egui::WidgetInfo::selected(eframe::egui::Role::CheckBox, !recording, mic.on, &name)
                        });
                        check.on_hover_text(name);
                    }
                    let edit = eframe::egui::TextEdit::singleline(&mut mic.name)
                        .desired_width(84.0)
                        .margin(vec2(7.0, 4.0))
                        .char_limit(40);
                    ui.add_enabled(!recording, edit).on_hover_text("Who speaks here");
                    if *i + 1 < count {
                        let button = ui.add_enabled(!recording, eframe::egui::Button::selectable(mic.stereo, "Stereo"));
                        let about = format!(
                            "Records inputs {} and {} together, as left and right: a mixer or a stereo microphone",
                            *i + 1,
                            *i + 2
                        );
                        if button.on_hover_text(about).clicked() {
                            mic.stereo = !mic.stereo;
                        }
                    }
                    let (word, color) = parts::verdict(level);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_sized(
                            vec2(54.0, 17.0),
                            eframe::egui::Label::new(RichText::new(word).size(theme::SMALL).color(color)),
                        );
                        if let [left, right] = levels {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                parts::meter(ui, left, 8.0);
                                parts::meter(ui, right, 8.0);
                            });
                        } else {
                            parts::meter(ui, level, 18.0);
                        }
                    });
                });
            }
        });
    }
}

/// Each camera with its picture. Only where the system has cameras for us.
fn cameras(ui: &mut Ui, state: &mut State) {
    if !podbooth_camera::WORKS {
        return;
    }
    let recording = state.recording();
    ui.horizontal_wrapped(|ui| {
        heading(ui, "Cameras");
        match (state.cameras.found.as_deref(), state.cameras.room()) {
            (None, _) => dim(ui, "Looking for them"),
            (Some([]), _) => dim(ui, "None found. An iPhone near this Mac works too."),
            (_, None) => dim(ui, "Switch on whoever should be seen"),
            (_, Some(room)) => {
                let (hours, minutes) = (room / 3600, room / 60 % 60);
                let text = if hours > 0 { format!("{hours} h {minutes} min") } else { format!("{minutes} min") };
                let color = if hours > 0 { DIM } else { RED_TEXT };
                ui.label(RichText::new(format!("Room on the disk for {text}")).size(theme::SMALL).color(color))
            }
        };
    });
    let found = state.cameras.found.clone().unwrap_or_default();
    ui.with_layout(Layout::left_to_right(Align::Min).with_main_wrap(true), |ui| {
        for device in &found {
            let Some(choice) = state.settings.cameras.get_mut(&device.id) else { continue };
            let eye = state.cameras.eyes.iter_mut().find(|e| e.id == device.id);
            ui.allocate_ui(vec2(theme::CAMERA, 0.0), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(theme::CAMERA);
                    ui.horizontal(|ui| {
                        let check = ui.add_enabled(!recording, eframe::egui::Checkbox::without_text(&mut choice.on));
                        let label = format!("Use {}", device.name);
                        check.widget_info(|| {
                            eframe::egui::WidgetInfo::selected(eframe::egui::Role::CheckBox, !recording, choice.on, &label)
                        });
                        check.on_hover_text(label);
                        let edit = eframe::egui::TextEdit::singleline(&mut choice.name)
                            .desired_width(ui.available_width() - 16.0)
                            .margin(vec2(7.0, 4.0))
                            .char_limit(40);
                        ui.add_enabled(!recording, edit)
                            .on_hover_text("Who this camera shows. Use the same name as for the microphone.");
                    });
                    if let Some(eye) = eye {
                        ui.push_id("picture", |ui| parts::camera(ui, eye));
                    }
                    ui.add(eframe::egui::Label::new(RichText::new(&device.name).size(theme::SMALL).color(DIM)).truncate());
                });
            });
        }
    });
}

/// What viewers read about each person.
fn names(ui: &mut Ui, state: &mut State, take: &Take) {
    let Some(show) = state.show_mut().filter(|s| !s.info.nameless) else { return };
    let mut changed = false;
    let mut people: Vec<String> = Vec::new();
    for (_, name) in take.cameras() {
        if !people.contains(&name) {
            people.push(name);
        }
    }
    ui.horizontal_wrapped(|ui| {
        for name in &people {
            // All of one person stays on one line.
            ui.allocate_ui(vec2(330.0, theme::BUTTON), |ui| {
                ui.horizontal(|ui| {
                    let mut person = show.info.people.iter().find(|p| p.name == *name).cloned().unwrap_or_default();
                    let hint = |text: &str| RichText::new(text).color(DIM.gamma_multiply(0.7));
                    let fields = [
                        (&mut person.title, 130.0, name.as_str(), "Name"),
                        (&mut person.line, 170.0, "Second line", "Second line"),
                    ];
                    let mut typed = false;
                    for (text, width, empty, what) in fields {
                        let edit = eframe::egui::TextEdit::singleline(text)
                            .hint_text(hint(empty))
                            .desired_width(width)
                            .margin(vec2(7.0, 4.0))
                            .char_limit(60);
                        typed |= ui.add(edit).on_hover_text(format!("{what} of {name} in the video")).changed();
                    }
                    if typed {
                        let (title, line) = (person.title, person.line);
                        let kept = show.info.person_mut(name);
                        (kept.title, kept.line) = (title, line);
                        changed = true;
                    }
                });
            });
        }
    });
    if changed {
        state.touch();
    }
}

/// The films of a take.
fn films(ui: &mut Ui, state: &mut State, take: &Take) {
    if take.films.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        heading(ui, "Cameras");
        let several = state.screens.len() > 1;
        if several {
            let about = "Shows whoever talks. A camera belongs to the microphone with the same name.";
            if ui.add_enabled(!state.outlines.is_empty(), Button::new("Follow who talks")).on_hover_text(about).clicked() {
                state.follow_voices();
            }
            if !take.angles().is_empty() && ui.button("Only one camera").clicked() {
                state.change("", |t| {
                    t.forget_angles();
                    true
                });
            }
        }
        let folder = state.episode().map(|e| e.folder.clone());
        if let (true, Some(folder), Some(film)) = (cfg!(target_os = "macos"), folder, take.films.first())
            && ui.button("Show in Finder").clicked()
        {
            let _ = std::process::Command::new("open").arg("-R").arg(folder.join(&film.file)).spawn();
        }
        if let Some(show) = state.show_mut() {
            let mut names = !show.info.nameless;
            let about = "Whoever appears in the video gets a name for a few seconds";
            if ui.checkbox(&mut names, "Names on screen").on_hover_text(about).changed() {
                show.info.nameless = !names;
                state.touch();
            }
        }
        if several {
            dim(ui, "Click a picture to show it from the white line on");
        }
    });
    names(ui, state, take);
    let (at, mut chosen) = (state.at, None);
    let seen = take.seen(at).map(str::to_owned);
    let shown = state.names();
    ui.with_layout(Layout::left_to_right(Align::Min).with_main_wrap(true), |ui| {
        for screen in &mut state.screens {
            // What one shows must not change who the next one is, or a click is lost.
            let on = seen.as_ref() == Some(&screen.camera);
            if ui.push_id(screen.camera.clone(), |ui| parts::screen(ui, screen, at, on, if on { &shown } else { &[] })).inner {
                chosen = Some(screen.camera.clone());
            }
        }
        if state.screens.len() > 1 && parts::everyone(ui, &state.screens, at, seen.as_deref() == Some(EVERYONE), &shown) {
            chosen = Some(EVERYONE.to_owned());
        }
    });
    if let Some(camera) = chosen.filter(|c| seen.as_ref() != Some(c)) {
        state.look_at(&camera);
    }
    if state.screens.len() > 1 {
        parts::angles(ui, take, state.view, at);
    }
}

pub fn edit(ui: &mut Ui, state: &mut State, area: Rect) {
    within(ui, "edit", area, |ui| {
        ScrollArea::vertical().show(ui, |ui| {
            glass(ui, |ui| {
                let Some(take) = state.current().cloned() else {
                    heading(ui, "Nothing recorded yet");
                    dim(ui, "Your takes appear here, with a track for each microphone.");
                    if main_button(ui, "Go to Record", true).clicked() {
                        state.room = Room::Record;
                    }
                    return;
                };
                let length = take.seconds();
                ui.horizontal_wrapped(|ui| {
                    let (which, name) =
                        if state.playing() { (Icon::Pause, "Pause (Space)") } else { (Icon::Play, "Play (Space)") };
                    if parts::icon_button(ui, which, icons::LARGE, name, !state.recording()).clicked() {
                        state.play_or_pause();
                    }
                    let clock = format!("{} / {}", parts::time(state.at), parts::time(length));
                    ui.label(RichText::new(clock).monospace().size(theme::TITLE).color(TEXT));
                    if parts::icon_button(ui, Icon::Marker, icons::SMALL, "Set marker (M)", true).clicked() {
                        state.add_marker();
                    }
                    let takes: Vec<u32> =
                        state.episode().map(|e| e.info.takes.iter().map(|t| t.number).collect()).unwrap_or_default();
                    for number in takes {
                        if ui.selectable_label(number == take.number, format!("Take {number}")).clicked() && number != take.number
                        {
                            state.show_take(Some(number));
                        }
                    }
                });
                state.still_missing(ui, &take);
                films(ui, state, &take);
                cutting(ui, state, &take);
                let (count, open) = (take.tracks.len() as f32, area.width() >= 780.0);
                // Room for the lines below: each voice, the fades, and the markers.
                let below = if take.films.is_empty() { 0.0 } else { theme::BUTTON * 2.0 + theme::CAMERA * 9.0 / 16.0 + 50.0 }
                    + if open { 50.0 * (count + 1.0) + 20.0 } else { 0.0 }
                    + if take.markers.is_empty() { 0.0 } else { 62.0 }
                    + if take.cues.is_empty() { 0.0 } else { theme::BUTTON + 8.0 };
                let height = ((area.height() - 256.0 - below) / count - 8.0).clamp(52.0, 200.0);
                let strip = parts::Strip {
                    view: state.view,
                    at: state.at,
                    markers: &take.markers,
                    cuts: take.cuts(),
                    cues: &take.cues,
                    selection: state.selection,
                };
                let mut touch = None;
                for (i, track) in take.tracks.iter().enumerate() {
                    let outline = state.outlines.get(i).map_or(&[][..], Vec::as_slice);
                    touch = parts::waveform(ui, &track.name, outline, &strip, height).or(touch);
                }
                match touch {
                    Some(Touch::Go(at)) => {
                        // A click on a cut selects it, to bring it back.
                        state.selection = take.cuts().iter().copied().find(|(a, b)| (*a..*b).contains(&at));
                        state.go_to(at);
                    }
                    Some(Touch::Select(part)) => state.selection = Some(part),
                    Some(Touch::Zoom { factor, around }) => state.zoom(factor, around),
                    Some(Touch::Move(by)) => state.look(state.view.0 + by, state.view.1 - state.view.0),
                    None => {}
                }
                if state.view.1 - state.view.0 < length - 0.001
                    && let Some(middle) = parts::overview(ui, state.view, length)
                {
                    let wide = state.view.1 - state.view.0;
                    state.look(middle - wide / 2.0, wide);
                }
                chapters(ui, state);
                cues(ui, state, &take);
                eframe::egui::CollapsingHeader::new("Voices and fades")
                    .default_open(open)
                    .show(ui, |ui| voices(ui, state, &take));
                ui.add_space(4.0);
                if main_button(ui, "Go to Publish", !state.recording()).clicked() {
                    state.room = Room::Publish;
                }
            })
        })
    });
}

/// Markers, which are chapters once they have a name.
fn chapters(ui: &mut Ui, state: &mut State) {
    let Some(markers) = state.markers_mut().filter(|m| !m.is_empty()) else { return };
    dim(ui, "Markers. One with a name becomes a chapter for listeners.");
    let (mut go, mut remove, mut changed) = (None, None, false);
    ui.horizontal_wrapped(|ui| {
        for (i, marker) in markers.iter_mut().enumerate() {
            // All of one marker stays on one line.
            ui.allocate_ui(vec2(232.0, theme::BUTTON), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui.button(parts::time(marker.at)).on_hover_text("Go there").clicked() {
                        go = Some(marker.at);
                    }
                    let hint = RichText::new("Name of the chapter").color(DIM.gamma_multiply(0.7));
                    let edit = eframe::egui::TextEdit::singleline(&mut marker.name)
                        .hint_text(hint)
                        .desired_width(120.0)
                        .margin(vec2(7.0, 4.0))
                        .char_limit(100);
                    changed |= ui.add(edit).changed();
                    let button = ui.button("X").on_hover_text("Remove this marker");
                    let name = format!("Remove marker {}", i + 1);
                    button.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, &name));
                    if button.clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
    });
    if let Some(i) = remove {
        markers.remove(i);
        changed = true;
    }
    if changed {
        state.touch();
    }
    if let Some(at) = go {
        state.go_to(at);
    }
}

/// Sounds at moments of the take.
fn cues(ui: &mut Ui, state: &mut State, take: &Take) {
    let free = !state.recording();
    ui.horizontal_wrapped(|ui| {
        for (i, cue) in take.cues.iter().enumerate() {
            ui.allocate_ui(vec2(248.0, theme::BUTTON), |ui| {
                ui.push_id(("cue", i), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if ui.button(parts::time(cue.at)).on_hover_text("Go there").clicked() {
                            state.go_to(cue.at);
                        }
                        let name = eframe::egui::Label::new(RichText::new(&cue.clip.name).color(theme::BLUE));
                        ui.add_sized(vec2(86.0, theme::BUTTON), name.truncate());
                        let mut gain = cue.clip.gain;
                        ui.add_enabled_ui(free, |ui| {
                            if parts::volume(ui, &cue.clip.name, &mut gain) {
                                state.change(&format!("cue {i}"), |t| {
                                    t.cues[i].clip.gain = gain;
                                    true
                                });
                            }
                            let button = ui.button("X").on_hover_text("Remove this sound");
                            let name = format!("Remove sound {}", i + 1);
                            button.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, free, &name));
                            if button.clicked() {
                                state.change("", |t| {
                                    t.cues.remove(i);
                                    true
                                });
                            }
                        });
                    });
                });
            });
        }
    });
}

fn voices(ui: &mut Ui, state: &mut State, take: &Take) {
    ui.add_enabled_ui(!state.recording(), |ui| {
        for (i, track) in take.tracks.iter().enumerate() {
            let mut voice = track.voice.clone();
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let name = eframe::egui::Label::new(RichText::new(&track.name).font(theme::heavy(theme::BODY)).color(TEXT));
                    ui.add_sized(vec2(78.0, theme::BUTTON), name.truncate());
                    parts::slider(ui, "Volume", &mut voice.gain, -12.0..=12.0, " dB");
                    parts::side(ui, &mut voice.side);
                    let mut percent = voice.noise * 100.0;
                    if parts::slider(ui, "Remove noise", &mut percent, 0.0..=100.0, " %") {
                        voice.noise = percent.round() / 100.0;
                    }
                    ui.checkbox(&mut voice.even, "Even loudness")
                        .on_hover_text("As loud as the others, and no sudden loud moments");
                    ui.checkbox(&mut voice.low_cut, "Less rumble").on_hover_text("Removes footsteps, wind and bumps below 80 Hz");
                    ui.checkbox(&mut voice.mute, "Mute");
                });
                if !voice.hushed.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        let count = voice.hushed.len();
                        let moments = if count == 1 { "1 moment is".to_owned() } else { format!("{count} moments are") };
                        dim(ui, format!("{moments} left out: coughs, or words behind the scenes."));
                        let about = "The recording still has them. Undo brings it back as it is now.";
                        let button = ui.button("Put back in").on_hover_text(about);
                        let name = format!("Put back in, {}", track.name);
                        button.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, &name));
                        if button.clicked() {
                            voice.hushed.clear();
                        }
                    });
                }
            });
            if voice != track.voice {
                let what = format!("voice {i}");
                state.change(&what, |t| {
                    t.tracks[i].voice = voice;
                    true
                });
            }
        }
        let any = state.show().is_some_and(|s| {
            let m = &s.info.music;
            [&m.intro, &m.outro, &m.background].iter().any(|f| !f.is_empty())
        });
        let mut with = state.episode().is_some_and(|e| !e.info.bare);
        if any && ui.checkbox(&mut with, "Intro, outro and background music in this episode").changed() {
            state.set_bare(!with);
        }
        ui.horizontal_wrapped(|ui| {
            let (mut fade_in, mut fade_out) = (take.fade_in as f32, take.fade_out as f32);
            let most = (take.kept_seconds() / 2.0).min(10.0) as f32;
            if parts::slider(ui, "Fade in", &mut fade_in, 0.0..=most, " s") {
                state.change("fade in", |t| {
                    t.fade_in = f64::from(fade_in);
                    true
                });
            }
            if parts::slider(ui, "Fade out", &mut fade_out, 0.0..=most, " s") {
                state.change("fade out", |t| {
                    t.fade_out = f64::from(fade_out);
                    true
                });
            }
        });
    });
}

fn cutting(ui: &mut Ui, state: &mut State, take: &Take) {
    let free = !state.recording();
    let press =
        |ui: &mut Ui, on: bool, name: &str, about: &str| ui.add_enabled(on, Button::new(name)).on_hover_text(about).clicked();
    ui.horizontal_wrapped(|ui| {
        if press(ui, free && state.selection.is_some(), "Cut", "Leaves the selected part out (Delete)") {
            state.cut();
        }
        if state.can_restore() && press(ui, free, "Bring back", "Takes back what was cut here") {
            state.restore();
        }
        if press(ui, free && state.at > 0.05, "Trim start", "Cuts everything before the white line") {
            state.trim(true);
        }
        if press(
            ui,
            free && state.at < take.seconds() - 0.05 && state.at > 0.05,
            "Trim end",
            "Cuts everything after the white line",
        ) {
            state.trim(false);
        }
        let names: Vec<String> = state.show().map(|s| s.info.sounds.iter().map(|c| c.name.clone()).collect()).unwrap_or_default();
        if !names.is_empty() {
            ui.add_enabled_ui(free, |ui| {
                ui.menu_button("Add sound", |ui| {
                    for (i, name) in names.iter().enumerate() {
                        if ui.button(name).clicked() {
                            state.add_cue(i);
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("Puts one of the show's sounds where the white line is");
            });
        }
        if press(ui, state.can_undo(), "Undo", "Command or Ctrl + Z") {
            state.undo();
        }
        if press(ui, state.can_redo(), "Redo", "Shift + Command or Ctrl + Z") {
            state.redo();
        }
        let wide = state.view.1 - state.view.0;
        if press(ui, wide > 0.5, "Zoom in", "+, or pinch") {
            state.zoom(0.5, state.at);
        }
        if press(ui, wide < take.seconds() - 0.001, "Zoom out", "-, or pinch") {
            state.zoom(2.0, state.at);
        }
    });
    let kept = take.kept_seconds();
    let mut text = match state.selection {
        Some((a, b)) => format!("Selected {} to {}, {:.1} seconds.", parts::exact(a), parts::exact(b), b - a),
        None => "Drag across the sound to select a part. Your recordings are never changed.".to_owned(),
    };
    if !take.cuts().is_empty() {
        text += &format!("  {} long after cuts.", parts::exact(kept));
    }
    dim(ui, text);
}

pub fn publish(ui: &mut Ui, state: &mut State, size: Size, area: Rect) {
    if size == Size::Compact {
        within(ui, "publish", area, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                sound(ui, state);
                ui.add_space(GAP);
                server(ui, state);
            })
        });
        return;
    }
    let (a, b) = area.split_left_right_at_x(area.left() + area.width() * 0.44);
    within(ui, "sound", a.with_max_x(a.right() - GAP), |ui| ScrollArea::vertical().show(ui, |ui| sound(ui, state)));
    within(ui, "server", b, |ui| ScrollArea::vertical().show(ui, |ui| server(ui, state)));
}

/// The video of a take with cameras.
fn video(ui: &mut Ui, state: &mut State, take: &Take) {
    if take.films.is_empty() || !podbooth_camera::WORKS {
        return;
    }
    ui.separator();
    heading(ui, "The video");
    dim(
        ui,
        "MP4 in 1080p with the same sound, your cuts and your choice of cameras, for YouTube or Spotify. Your own server gets a smaller one.",
    );
    let path = state.episode().map(|e| e.movie(Format::Full)).filter(|p| p.is_file());
    let ready = state.has_movie(Format::Full);
    if ready {
        ui.label(RichText::new("The video is ready").font(theme::heavy(theme::BODY)).color(GREEN));
        if let Some(done) = &state.movie {
            dim(ui, format!("{}  ·  {}", parts::time(done.seconds), parts::size(done.bytes)));
        }
    } else if path.is_some() {
        ui.label(RichText::new("The video is older than your last change. Make it again.").color(GOLD));
    }
    ui.horizontal_wrapped(|ui| {
        let name = if ready { "Make the video again" } else { "Make the video" };
        if ui.add_enabled(!state.busy(), Button::new(name)).clicked() {
            state.make_movie(Format::Full);
        }
        if let Some(path) = path.filter(|_| ready)
            && ui.button("Show in Finder").clicked()
        {
            let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
        }
    });
}

fn sound(ui: &mut Ui, state: &mut State) {
    glass(ui, |ui| {
        heading(ui, "1. The sound");
        let Some(take) = state.current().cloned() else {
            dim(ui, "Record something first.");
            if main_button(ui, "Go to Record", true).clicked() {
                state.room = Room::Record;
            }
            return;
        };
        dim(
            ui,
            format!(
                "Take {}, {}. All microphones are mixed and brought to podcast loudness.",
                take.number,
                parts::time(state.sound().map_or(0.0, |s| s.seconds()))
            ),
        );
        state.still_missing(ui, &take);
        if state.plan.is_some() {
            dim(ui, "Publishing is under way.");
            return;
        }
        if let Some(job) = &state.finishing {
            parts::progress(ui, job.part(), "Making the MP3");
            if ui.button("Cancel").clicked() {
                job.cancel();
            }
            return;
        }
        if let Some((job, ..)) = &state.shooting {
            parts::progress(ui, job.part(), "Making the video");
            if ui.button("Cancel").clicked() {
                job.cancel();
            }
            return;
        }
        if state.outdated() {
            ui.label(RichText::new("The MP3 is older than your last change. Make it again.").color(GOLD));
        } else if let Some(done) = &state.finished {
            ui.label(RichText::new("The MP3 is ready").font(theme::heavy(theme::BODY)).color(GREEN));
            dim(ui, format!("{}  ·  {}", parts::time(done.seconds), parts::size(done.bytes)));
            dim(ui, format!("Loudness {:.1} LUFS stereo, highest peak {:.1} dBTP", done.loudness, done.peak));
        } else if state.has_export() {
            ui.label(RichText::new("There is an MP3 of this episode").color(GREEN));
        }
        // One main button at a time. With a server, that is publishing, which makes what is missing.
        let clicked = if state.has_export() {
            ui.button("Make it again").clicked()
        } else if state.server.check().is_ok() {
            ui.add_enabled(!state.busy(), Button::new("Make the MP3")).clicked()
        } else {
            main_button(ui, "Make the MP3", !state.busy()).clicked()
        };
        if clicked {
            state.make_mp3();
        }
        video(ui, state, &take);
    });
}

fn server(ui: &mut Ui, state: &mut State) {
    if state.show.is_none() {
        return;
    }
    glass(ui, |ui| {
        heading(ui, "2. Your server");
        dim(ui, "Always encrypted. The password goes into the system's keychain, once it has worked.");
        let sending = state.plan.is_some();
        let mut changed = false;
        ui.add_enabled_ui(!sending, |ui| {
            let s = &mut state.server;
            ui.horizontal_wrapped(|ui| {
                for method in Method::ALL {
                    let chosen = s.method == method;
                    let words = RichText::new(method.label()).color(if chosen { NAVY } else { eframe::egui::Color32::WHITE });
                    let button = Button::new(words).fill(if chosen { GOLD } else { theme::RAISED }).selected(chosen);
                    if ui.add(button).clicked() && !chosen {
                        s.method = method;
                        changed = true;
                    }
                }
            });
            if s.method == Method::Https {
                changed |= field(ui, "Address of the folder", "https://upload.example.com/show", &mut s.address).changed();
                changed |= field(ui, "User name (leave empty to use a token)", "", &mut s.user).changed();
            } else {
                changed |= field(ui, "Server", "example.com", &mut s.address).changed();
                ui.columns(2, |uis| {
                    changed |= field(&mut uis[0], "User name", "", &mut s.user).changed();
                    let mut port = if s.port == 0 { String::new() } else { s.port.to_string() };
                    if field(&mut uis[1], "Port", "22", &mut port).changed() {
                        s.port = port.trim().parse().unwrap_or(0);
                        changed = true;
                    }
                });
                changed |= field(ui, "Folder on the server", "/var/www/example.com/html/show", &mut s.folder).changed();
                ui.horizontal_wrapped(|ui| {
                    let name = s.key.as_ref().and_then(|k| k.file_name()).map(|n| n.to_string_lossy().into_owned());
                    if ui.button("Choose a key file").clicked() {
                        let start = std::env::home_dir().unwrap_or_default().join(".ssh");
                        if let Some(file) = rfd::FileDialog::new().set_directory(start).pick_file() {
                            s.key = Some(file);
                            changed = true;
                        }
                    }
                    match name {
                        Some(name) => {
                            ui.label(RichText::new(format!("Key: {name}")).color(TEXT));
                            if ui.button("Use a password").clicked() {
                                s.key = None;
                                changed = true;
                            }
                        }
                        None => {
                            dim(ui, "or use a password");
                        }
                    }
                });
            }
            let name = match (s.method, s.user.is_empty(), &s.key) {
                (Method::Https, true, _) => "Token",
                (Method::Https, ..) | (_, _, None) => "Password",
                _ => "Passphrase of the key, if it has one",
            };
            parts::secret(ui, name, "Empty: use the one in the keychain", &mut state.secret.0);
            changed |= field(ui, "Where listeners find that folder", "https://example.com/show", &mut s.public_url).changed();
        });
        if changed {
            state.touch();
        }
        if state.plan.is_some() {
            let cancel = |ui: &mut Ui| ui.button("Cancel").clicked();
            if let Some(job) = &state.finishing {
                parts::progress(ui, job.part(), "Making the MP3");
                if cancel(ui) {
                    job.cancel();
                }
            } else if let Some((job, ..)) = &state.shooting {
                parts::progress(ui, job.part(), "Making the video");
                if cancel(ui) {
                    job.cancel();
                }
            } else if let Some(job) = &state.sending {
                parts::progress(ui, job.part(), if job.lost() { "Connection lost. Trying again" } else { "Sending" });
                if cancel(ui) {
                    job.cancel();
                }
            }
            return;
        }
        if state.show().is_some_and(|s| s.info.cover.is_empty()) {
            ui.label(RichText::new("Apple Podcasts needs a cover picture. Choose one in Plan.").color(GOLD));
        }
        let length = state.sound().map_or(0.0, |s| s.seconds());
        let films = podbooth_camera::WORKS && state.current().is_some_and(|t| !t.films.is_empty());
        if let (true, Some(show)) = (films, state.show_mut()) {
            let mut video = !show.info.audio_only;
            let size = parts::size(podbooth_camera::Quality::WEB.bytes(length));
            let about = "In 720p, for your web site and for podcast apps that show videos. The others play the MP3";
            if ui.checkbox(&mut video, format!("Send the video too, about {size}")).on_hover_text(about).changed() {
                show.info.audio_only = !video;
                state.touch();
            }
        }
        let published =
            state.episode().and_then(|e| e.info.published.as_ref()).map(|p| p.date.strftime("%B %-d, %Y").to_string());
        if state.has_export() || state.current().is_some() && state.server.check().is_ok() {
            let words = if published.is_some() { "Publish again" } else { "Publish episode" };
            if main_button(ui, words, !state.busy()).clicked() {
                state.publish(None);
            }
        } else {
            dim(ui, "Fill this in, and one click makes the files and sends them. Or make the MP3 first.");
        }
        if let Some(date) = published {
            ui.label(RichText::new(format!("Published on {date}")).color(GREEN));
        }
        match &state.public {
            Some(Ok(urls)) => {
                ui.label(RichText::new("Checked: listeners can download it").color(GREEN));
                for url in urls {
                    ui.hyperlink(url);
                }
            }
            Some(Err(why)) => {
                ui.label(RichText::new(format!("It is on the server, but not at its public address: {why}")).color(GOLD));
            }
            None => {}
        }
    });
}
