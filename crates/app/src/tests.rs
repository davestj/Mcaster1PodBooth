// SPDX-License-Identifier: GPL-3.0-or-later
//! Clicks through the window without one. No sound device is touched.

use std::path::PathBuf;

use eframe::egui::{self, accesskit::Role, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use podbooth_codecs::TakeWriter;
use podbooth_core::Clip;

use crate::state::{Mic, Recorder, Room, State, tracks};
use crate::window::View;

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("podbooth-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

fn window(folder: &std::path::Path, width: f32, height: f32) -> Harness<'static, Option<View>> {
    let folder = folder.to_owned();
    let draw = move |ui: &mut egui::Ui, view: &mut Option<View>| {
        let view = view.get_or_insert_with(|| View::new(ui.ctx(), State::new(folder.clone())).unwrap());
        view.logic(ui.ctx());
        view.ui(ui);
    };
    let mut harness = Harness::builder().with_size(vec2(width, height)).build_ui_state(draw, None);
    harness.run_steps(4);
    harness
}

fn state<'a>(harness: &'a mut Harness<'static, Option<View>>) -> &'a mut State {
    &mut harness.state_mut().as_mut().unwrap().state
}

fn type_in(harness: &mut Harness<'static, Option<View>>, name: &str, text: &str) {
    let field = harness.get_by_role_and_label(Role::TextInput, name);
    field.focus();
    field.type_text(text);
    harness.run_steps(3);
}

fn click(harness: &mut Harness<'static, Option<View>>, name: &str) {
    harness.get_by_label(name).click();
    harness.run_steps(4);
}

/// Opens the Record room and waits for the microphone. What is found there, or that there is none, moves everything below
/// it, and a click in that moment would miss.
fn open_record(harness: &mut Harness<'static, Option<View>>) {
    click(harness, "Record");
    for _ in 0..500 {
        if !matches!(state(harness).recorder, Recorder::Off | Recorder::Opening) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        harness.run_steps(1);
    }
    harness.run_steps(2);
}

/// A take of two people, one of them interrupted by a crash.
fn record(state: &mut State, crashed: bool) {
    let episode = &mut state.episodes[0];
    let take = episode.begin_take(48_000, &["Host".into(), "Guest 1".into()]).unwrap().clone();
    for (n, path) in episode.paths(&take).iter().enumerate() {
        let mut writer = TakeWriter::create(path, 1, 48_000).unwrap();
        let tone = |i: i32| ((f64::from(i) * 0.03 * (n + 1) as f64).sin() * 900_000.0) as i32;
        writer.write(&(0..48_000 * 4).map(tone).collect::<Vec<_>>()).unwrap();
        if crashed { std::mem::forget(writer) } else { assert_eq!(writer.finish().unwrap(), 48_000 * 4) }
    }
    if !crashed {
        let take = episode.info.takes.last_mut().unwrap();
        (take.frames, take.complete) = (48_000 * 4, true);
    }
    episode.save().unwrap();
}

#[test]
fn from_nothing_to_an_mp3() {
    let folder = folder("first");
    let mut harness = window(&folder, 1180.0, 760.0);
    type_in(&mut harness, "Name of the show", "Friday Night Talk");
    click(&mut harness, "Create show");
    type_in(&mut harness, "Title of the new episode", "Pilot");
    click(&mut harness, "Create episode");
    assert_eq!(state(&mut harness).episode().unwrap().info.title, "Pilot");
    record(state(&mut harness), true);
    drop(harness);

    // Started again after the crash.
    let mut harness = window(&folder, 1180.0, 760.0);
    let news = state(&mut harness).news.as_ref().map(|n| n.text.clone());
    let take = state(&mut harness).current().unwrap_or_else(|| panic!("{news:?}")).clone();
    assert!(take.complete && take.seconds() == 4.0, "{take:?}");
    assert!(state(&mut harness).news.as_ref().unwrap().text.contains("Rescued"));
    click(&mut harness, "Edit");
    click(&mut harness, "Set marker (M)");
    assert_eq!(state(&mut harness).current().unwrap().markers.len(), 1);
    click(&mut harness, "Publish");
    click(&mut harness, "Make the MP3");
    for _ in 0..600 {
        if state(&mut harness).finished.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        harness.step();
    }
    harness.run_steps(4);
    let done = state(&mut harness).finished.clone().unwrap();
    assert!((done.loudness - podbooth_codecs::LOUDNESS).abs() < 0.5 && done.peak <= podbooth_codecs::PEAK, "{done:?}");
    // An MP3 from before a change is not offered for publishing.
    assert!(state(&mut harness).has_export());
    click(&mut harness, "Edit");
    let track = harness.get_by_label("Track Host").rect();
    let at = |part: f32| egui::pos2(track.left() + track.width() * part, track.center().y);
    harness.drag_at(at(0.25));
    harness.hover_at(at(0.4));
    harness.run_steps(2);
    harness.drop_at(at(0.5));
    harness.run_steps(4);
    let (from, to) = state(&mut harness).selection.unwrap();
    assert!((from - 1.0).abs() < 0.05 && (to - 2.0).abs() < 0.05, "{from} to {to}");
    click(&mut harness, "Cut");
    let kept = state(&mut harness).current().unwrap().kept_seconds();
    assert!((kept - 3.0).abs() < 0.1, "{kept}");
    assert!(state(&mut harness).outdated());
    click(&mut harness, "Undo");
    assert!(state(&mut harness).has_export());
    click(&mut harness, "Redo");
    state(&mut harness).go_to(3.5);
    click(&mut harness, "Trim end");
    // Closer, and back again.
    click(&mut harness, "Zoom in");
    let (from, to) = state(&mut harness).view;
    assert!((to - from - 2.0).abs() < 0.001 && (from..=to).contains(&3.5), "{from} to {to}");
    let bar = harness.get_by_label("Part that is shown").rect();
    let left = egui::pos2(bar.left() + 1.0, bar.center().y);
    harness.drag_at(left);
    harness.drop_at(left);
    harness.run_steps(4);
    assert_eq!(state(&mut harness).view, (0.0, 2.0));
    click(&mut harness, "Zoom out");
    assert_eq!(state(&mut harness).view, (0.0, 4.0));
    // A click on what was cut selects it.
    harness.drag_at(at(0.4));
    harness.drop_at(at(0.4));
    harness.run_steps(4);
    click(&mut harness, "Bring back");
    let take = state(&mut harness).current().unwrap().clone();
    assert_eq!(take.cuts(), [(3.5, 4.0)]);
    // A dragged control is one step to undo.
    for gain in [1.0, 2.0, 3.0] {
        state(&mut harness).change("voice 0", |t| {
            t.tracks[0].voice.gain = gain;
            true
        });
    }
    click(&mut harness, "Undo");
    assert_eq!(state(&mut harness).current().unwrap().tracks[0].voice.gain, 0.0);
    harness.get_all_by_label("Even loudness").next().unwrap().scroll_to_me();
    harness.run_steps(20);
    harness.get_all_by_label("Even loudness").next().unwrap().click();
    harness.run_steps(4);
    assert!(state(&mut harness).current().unwrap().tracks[0].voice.even);
    state(&mut harness).markers_mut().unwrap()[0].name = "Hello".into();
    harness.run_steps(4);
    click(&mut harness, "Publish");
    assert!(harness.query_by_label("Publish episode").is_none());
    click(&mut harness, "Make the MP3");
    for _ in 0..600 {
        if state(&mut harness).finishing.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        harness.step();
    }
    harness.run_steps(4);
    let seconds = state(&mut harness).finished.clone().unwrap().seconds;
    assert!((seconds - 3.5).abs() < 0.001, "{seconds}");
    // Without a server nothing goes out, and nothing is called published.
    click(&mut harness, "Publish episode");
    assert!(state(&mut harness).news.as_ref().unwrap().bad);
    assert!(state(&mut harness).episode().unwrap().info.published.is_none());
    std::fs::remove_dir_all(folder).unwrap();
}

/// Every button and field has to be in the window or in something that scrolls, at every size.
#[test]
fn every_room_fits_every_window() {
    let folder = folder("sizes");
    let mut harness = window(&folder, 1180.0, 760.0);
    type_in(&mut harness, "Name of the show", "A show with quite a long name, as people like them");
    click(&mut harness, "Create show");
    type_in(&mut harness, "Title of the new episode", "An episode with an even longer title than the show has");
    click(&mut harness, "Create episode");
    record(state(&mut harness), false);
    let names = ["Opening theme with a name that is long", "Applause", "Ding", "Closing", "Phone", "Door"];
    let clip = |name: &&str| Clip { name: name.to_string(), file: podbooth_core::slug(name), gain: 0.0, seconds: 3.0 };
    state(&mut harness).show_mut().unwrap().info.sounds = names.iter().map(clip).collect();
    state(&mut harness).show_mut().unwrap().info.music.intro = podbooth_core::slug(names[0]);
    state(&mut harness).show_mut().unwrap().save().unwrap();
    drop(harness);
    std::thread::scope(|threads| {
        for size in [(640.0, 480.0), (960.0, 640.0), (1440.0, 900.0), (2560.0, 1440.0)] {
            let folder = &folder;
            threads.spawn(move || fits(folder, size.0, size.1));
        }
    });
    std::fs::remove_dir_all(folder).unwrap();
}

fn fits(folder: &std::path::Path, width: f32, height: f32) {
    for room in [Room::Plan, Room::Edit, Room::Publish] {
        let mut harness = window(folder, width, height);
        state(&mut harness).room = room;
        state(&mut harness).zoom(0.5, 1.0);
        state(&mut harness).selection = Some((1.0, 2.0));
        state(&mut harness).go_to(1.0);
        for i in 0..5 {
            state(&mut harness).add_cue(i);
            state(&mut harness).markers_mut().unwrap().push(Default::default());
        }
        harness.run_steps(4);
        state(&mut harness).tell("Something went wrong with a very long explanation. ".repeat(6), true);
        harness.run_steps(4);
        let text = harness.get_by_label_contains("very long explanation").rect();
        let ok = harness.get_by_label("OK").rect();
        assert!(!text.intersects(ok) && ok.max.x <= width, "{text:?} and {ok:?} at {width}");
        for name in ["Plan", "Record", "Edit", "Publish", "Preferences"] {
            let rect = harness.get_by_label(name).rect();
            let inside = rect.min.x >= 0.0 && rect.min.y >= 0.0 && rect.max.x <= width && rect.max.y <= height;
            assert!(inside, "{name} is at {rect:?} in {room:?} at {width} x {height}");
        }
        for node in harness.get_all_by(|n| matches!(n.role(), Role::Button | Role::TextInput | Role::MultilineTextInput)) {
            let rect = node.rect();
            assert!(rect.min.x >= 0.0 && rect.max.x <= width, "{node:?} sticks out in {room:?} at {width}");
        }
    }
}

/// Through OpenSSH's own server, which only listens on this computer.
#[cfg(unix)]
#[test]
fn an_episode_goes_to_a_server() {
    use podbooth_publish::{Method, Server};
    use std::process::Command;

    let folder = folder("publish");
    let keys = folder.join("keys");
    let www = folder.join("www");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::create_dir_all(&www).unwrap();
    for key in ["host", "user"] {
        let made = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(keys.join(key)).status().unwrap();
        assert!(made.success());
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let config = format!(
        "ListenAddress 127.0.0.1\nPort {port}\nHostKey {0}/host\nPidFile none\nAuthorizedKeysFile {0}/user.pub\n\
         StrictModes no\nUsePAM no\nPasswordAuthentication no\nSubsystem sftp internal-sftp\n",
        keys.canonicalize().unwrap().display()
    );
    std::fs::write(keys.join("config"), config).unwrap();
    // Ends with the test, even a failed one.
    struct Sshd(std::process::Child);
    impl Drop for Sshd {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _sshd = Sshd(Command::new("/usr/sbin/sshd").args(["-D", "-f"]).arg(keys.join("config")).spawn().unwrap());
    std::thread::sleep(std::time::Duration::from_millis(500));

    let mut harness = window(&folder, 1180.0, 760.0);
    type_in(&mut harness, "Name of the show", "Friday Night Talk");
    click(&mut harness, "Create show");
    type_in(&mut harness, "Title of the new episode", "Pilot");
    click(&mut harness, "Create episode");
    let state = state(&mut harness);
    record(state, false);
    state.show_take(Some(1));
    let wait = |state: &mut State| {
        for _ in 0..1000 {
            state.update(0.02);
            if !state.busy() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("it never ended");
    };
    state.markers_mut().unwrap().push(podbooth_core::Marker { at: 1.0, name: "Hello".into() });
    let photo = folder.join("photo.png");
    image::RgbImage::from_pixel(1600, 1400, image::Rgb([255, 196, 46])).save(&photo).unwrap();
    state.choose_cover(photo);
    wait(state);
    let cover = state.show().unwrap().info.cover.clone();
    assert!(state.cover.is_some() && !cover.is_empty());
    // An intro of 6 seconds, 2 of them below the voice, which talks for 4.
    let theme = folder.join("Theme.wav");
    let mut writer = TakeWriter::create(&theme, 1, 44_100).unwrap();
    writer.write(&(0..44_100 * 6).map(|i| ((f64::from(i) * 0.05).sin() * 3e6) as i32).collect::<Vec<_>>()).unwrap();
    writer.finish().unwrap();
    state.add_sounds(vec![theme, folder.join("photo.png")]);
    while state.importing.is_some() {
        state.update(0.02);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(state.news.as_ref().unwrap().bad, "a picture is no sound");
    let show = state.show_mut().unwrap();
    assert_eq!((show.info.sounds.len(), show.info.sounds[0].name.as_str()), (1, "Theme"));
    show.info.music.intro = show.info.sounds[0].file.clone();
    show.info.music.overlap = 2.0;
    state.make_mp3();
    wait(state);
    assert!((state.finished.as_ref().unwrap().seconds - 8.0).abs() < 0.001);
    let args = ["-v", "error", "-show_streams", "-show_chapters", "-show_format", "-of", "default=nw=1"];
    if let Ok(probe) = Command::new("ffprobe").args(args).arg(state.episode().unwrap().export()).output() {
        let text = String::from_utf8(probe.stdout).unwrap() + &String::from_utf8(probe.stderr).unwrap();
        for line in [
            "codec_name=mjpeg",
            "width=1000",
            "TAG:title=Hello",
            "start_time=5.000000",
            "TAG:title=Pilot",
            "TAG:album=Friday Night Talk",
        ] {
            assert!(text.contains(line), "{line} is not in {text}");
        }
    }
    state.server = Server {
        method: Method::Sftp,
        address: "127.0.0.1".into(),
        port,
        user: std::env::var("USER").unwrap(),
        folder: www.canonicalize().unwrap().to_str().unwrap().into(),
        key: Some(keys.join("user")),
        // Nobody answers there.
        public_url: "https://127.0.0.1:9/show".into(),
        authority: None,
    };
    state.publish(None);
    wait(state);
    let print = state.question.clone().expect("a new server has to be accepted first");
    assert!(state.episode().unwrap().info.published.is_none());
    state.publish(Some(print));
    wait(state);
    let news = state.news.as_ref().unwrap();
    assert!(!news.bad, "{}", news.text);
    assert_eq!(std::fs::read(www.join("001-pilot.mp3")).unwrap(), std::fs::read(state.episode().unwrap().export()).unwrap());
    let feed = std::fs::read_to_string(www.join("feed.xml")).unwrap();
    assert!(feed.contains("https://127.0.0.1:9/show/001-pilot.mp3"), "{feed}");
    assert!(state.episode().unwrap().info.published.is_some());
    assert!(feed.contains(&format!("<itunes:image href=\"https://127.0.0.1:9/show/{cover}\"/>")), "{feed}");
    let sent = image::open(www.join(&cover)).unwrap();
    assert_eq!((sent.width(), sent.height()), (1400, 1400));
    // It arrived, but listeners can't get it, and that is said.
    assert!(matches!(&state.public, Some(Err(_))));
    // With a camera, one click makes both files anew and sends them.
    if podbooth_camera::WORKS && Command::new("ffmpeg").arg("-version").output().is_ok() {
        let path = state.episodes[0].begin_film("Host", "Host").unwrap();
        let args = ["-v", "error", "-f", "lavfi", "-i", "testsrc=s=1920x1080:r=30:d=4", "-c:v", "h264_videotoolbox"];
        assert!(Command::new("ffmpeg").args(args).arg(&path).status().unwrap().success());
        state.episodes[0].info.takes[0].films[0].seconds = 4.0;
        assert!(state.episodes[0].info.takes[0].cut((1.0, 2.0)));
        assert!(!state.has_export() && state.sends_video());
        state.publish(None);
        // A change while files are made: nothing goes out.
        state.episodes[0].info.title = "Pilot 2".into();
        wait(state);
        assert!(state.plan.is_none() && state.news.as_ref().unwrap().text.contains("nothing was sent"));
        state.episodes[0].info.title = "Pilot".into();
        // Canceling ends all of it.
        state.publish(None);
        while state.finishing.is_none() {
            state.update(0.02);
        }
        state.finishing.as_ref().unwrap().cancel();
        wait(state);
        assert!(state.plan.is_none() && !www.join("001-pilot.mp4").exists());
        state.publish(None);
        wait(state);
        assert!(!state.news.as_ref().unwrap().bad, "{}", state.news.as_ref().unwrap().text);
        let web = state.episodes[0].movie(podbooth_core::Format::Web);
        assert_eq!(std::fs::read(www.join("001-pilot.mp4")).unwrap(), std::fs::read(web).unwrap());
        let args = ["-v", "error", "-show_entries", "stream=codec_name,width,height:format=duration", "-of", "csv=p=0"];
        // The voice has 3 seconds left, and music covers at most half of it: 6 + 3 - 1.5.
        let probe = Command::new("ffprobe").args(args).arg(www.join("001-pilot.mp4")).output().unwrap();
        let text = String::from_utf8(probe.stdout).unwrap();
        assert!(text.contains("h264,1280,720") && text.contains("aac") && text.contains("7.5"), "{text}");
        let feed = std::fs::read_to_string(www.join("feed.xml")).unwrap();
        assert!(feed.contains("<podcast:source uri=\"https://127.0.0.1:9/show/001-pilot.mp4\"/>"), "{feed}");
        assert_eq!(std::fs::read(www.join("001-pilot.mp3")).unwrap(), std::fs::read(state.episodes[0].export()).unwrap());
        // Without the video, the feed forgets it.
        state.show_mut().unwrap().info.audio_only = true;
        state.publish(None);
        wait(state);
        assert!(!std::fs::read_to_string(www.join("feed.xml")).unwrap().contains("alternateEnclosure"));
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn inputs_become_tracks() {
    let mic = |on, name: &str, stereo| Mic { on, name: name.into(), stereo };
    let mics = [mic(true, "Mixer", true), mic(true, "Unused", false), mic(false, "Off", false), mic(true, "Guest", true)];
    // The last input has no partner, so it stays alone.
    assert_eq!(tracks(&mics), [("Mixer".to_owned(), vec![0, 1]), ("Guest".to_owned(), vec![3])]);
}

#[test]
fn the_teleprompter_rolls_and_keeps_its_place() {
    let folder = folder("prompter");
    let mut harness = window(&folder, 1180.0, 760.0);
    type_in(&mut harness, "Name of the show", "Friday Night Talk");
    click(&mut harness, "Create show");
    type_in(&mut harness, "Title of the new episode", "Pilot");
    click(&mut harness, "Create episode");
    let script = "Good evening and welcome to the show. ".repeat(40);
    state(&mut harness).episodes[0].info.script = script.clone();
    state(&mut harness).touch();
    open_record(&mut harness);
    click(&mut harness, "Teleprompter");
    let board = state(&mut harness).prompter.seats[0].board.clone();
    let look = || crate::prompter::lock(&board).clone();
    let words: Vec<String> =
        look().lines.iter().flat_map(|l| l.words.split_whitespace().map(str::to_owned).collect::<Vec<_>>()).collect();
    assert_eq!(words, script.split_whitespace().collect::<Vec<_>>(), "every word is shown");
    // 280 words at 130 in a minute, but for the last line.
    let left = look().scroll.left();
    assert!((115.0..130.0).contains(&left), "{left}");
    click(&mut harness, "Roll the script (Space)");
    assert!(look().scroll.running());
    click(&mut harness, "Hold the script (Space)");
    assert!(!look().scroll.running());
    harness.key_press(egui::Key::PageDown);
    harness.run_steps(3);
    let at = look().scroll.now();
    assert!((3.99..4.01).contains(&at), "{at}");
    // Larger letters: other lines, the same place in the text.
    let part = at / look().lines.len() as f64;
    state(&mut harness).settings.prompter.people[0].size = 9.0;
    harness.run_steps(3);
    let now = look();
    assert!((now.scroll.now() / now.lines.len() as f64 - part).abs() < 0.03);
    // A TV that isn't connected is waited for.
    state(&mut harness).settings.prompter.seat(0, "Samsung TV");
    harness.run_steps(3);
    harness.get_by_label_contains("Waiting for this screen");
    state(&mut harness).flush();
    drop(harness);
    let mut harness = window(&folder, 640.0, 480.0);
    assert_eq!(state(&mut harness).settings.prompter.people[0].screen, "Samsung TV");
    assert_eq!(state(&mut harness).episode().unwrap().info.script, script);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_wizard_notices_a_new_screen() {
    use crate::prompter::Screen;
    let screen =
        |index, name: &str, here| Screen { index, name: name.into(), pixels: (1920, 1080), place: egui::Rect::ZERO, here };
    let folder = folder("wizard");
    let mut harness = window(&folder, 1180.0, 760.0);
    type_in(&mut harness, "Name of the show", "Friday Night Talk");
    click(&mut harness, "Create show");
    state(&mut harness).prompter.screens = vec![screen(0, "Built-in", true)];
    open_record(&mut harness);
    click(&mut harness, "Teleprompter");
    click(&mut harness, "Connect a screen for Person 1");
    click(&mut harness, "A TV over Wi-Fi");
    harness.get_by_label_contains("Waiting for the new screen");
    // The TV is there, and gone again, and back.
    let both = vec![screen(0, "Built-in", true), screen(1, "Living room", false)];
    state(&mut harness).prompter.screens = both.clone();
    harness.run_steps(3);
    harness.get_by_label_contains("Do you see the test picture?");
    assert_eq!(state(&mut harness).settings.prompter.people[0].screen, "Living room");
    state(&mut harness).prompter.screens.pop();
    harness.run_steps(3);
    harness.get_by_label_contains("Waiting for the new screen");
    assert_eq!(state(&mut harness).settings.prompter.people[0].screen, crate::prompter::WINDOW);
    state(&mut harness).prompter.screens = both;
    harness.run_steps(3);
    // Not this one: it isn't forced on anyone again, but can still be chosen.
    click(&mut harness, "No, try another");
    click(&mut harness, "A monitor or TV with a cable");
    harness.get_by_label_contains("Waiting for the new screen");
    click(&mut harness, "Other ways");
    click(&mut harness, "Living room");
    // On to the next person, who takes another one.
    click(&mut harness, "Yes, and add another person");
    assert!(state(&mut harness).wizard.is_some() && state(&mut harness).settings.prompter.people.len() == 2);
    state(&mut harness).prompter.screens.push(screen(2, "Kitchen", false));
    harness.run_steps(3);
    click(&mut harness, "Kitchen");
    let boards = |s: &State| s.prompter.seats.iter().map(|s| crate::prompter::lock(&s.board).test.clone()).collect::<Vec<_>>();
    assert_eq!(boards(state(&mut harness)), [None, Some("Person 2".to_owned())]);
    click(&mut harness, "Yes, use this screen");
    let state = state(&mut harness);
    let screens: Vec<&str> = state.settings.prompter.people.iter().map(|p| p.screen.as_str()).collect();
    assert!(state.wizard.is_none() && state.prompter.on);
    assert_eq!((screens, boards(state)), (vec!["Living room", "Kitchen"], vec![None, None]));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn four_people_read_together() {
    let folder = folder("four");
    let mut harness = window(&folder, 1180.0, 760.0);
    type_in(&mut harness, "Name of the show", "Friday Night Talk");
    click(&mut harness, "Create show");
    type_in(&mut harness, "Title of the new episode", "Pilot");
    click(&mut harness, "Create episode");
    let info = &mut state(&mut harness).episodes[0].info;
    // Short enough for one line in the font of any system.
    info.script = "Person 1: Good evening.\nPerson 2: Hello.\n".repeat(30);
    info.scripts.insert("4".into(), "Only for the fourth.\n".repeat(20));
    state(&mut harness).touch();
    open_record(&mut harness);
    click(&mut harness, "Teleprompter");
    for _ in 0..3 {
        state(&mut harness).settings.prompter.add().unwrap();
        harness.run_steps(3);
    }
    state(&mut harness).settings.prompter.people[2].size = 9.0;
    harness.run_steps(3);
    let look = |s: &State, i: usize| crate::prompter::lock(&s.prompter.seats[i].board).clone();
    let others = |s: &State, i: usize| look(s, i).lines.iter().filter(|l| l.other).count();
    let now = state(&mut harness);
    assert_eq!((others(now, 0), others(now, 1), others(now, 3)), (30, 30, 0));
    assert!(look(now, 3).lines.iter().all(|l| l.words == "Only for the fourth."));
    // The same place in the text for all, whatever the size of their letters.
    now.prompter.step(20.0);
    let part = |s: &State, i: usize| look(s, i).scroll.now() / look(s, i).lines.len() as f64;
    assert!((part(now, 0) - part(now, 2)).abs() < 0.02);
    click(&mut harness, "Roll the script (Space)");
    assert!((0..4).all(|i| look(state(&mut harness), i).scroll.running()));
    // One leaves, and the others go on. The fourth keeps the script of their own.
    click(&mut harness, "Remove Person 2");
    let now = state(&mut harness);
    assert_eq!(now.settings.prompter.people.iter().map(|p| p.id).collect::<Vec<_>>(), [1, 3, 4]);
    assert!(look(now, 2).scroll.running() && look(now, 2).lines[0].words.starts_with("Only for the"));
    now.flush();
    drop(harness);
    let mut harness = window(&folder, 640.0, 480.0);
    assert_eq!(state(&mut harness).episode().unwrap().info.scripts.len(), 1);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn cameras_are_switched_in_edit() {
    let folder = folder("films");
    let mut harness = window(&folder, 1180.0, 760.0);
    type_in(&mut harness, "Name of the show", "Friday Night Talk");
    click(&mut harness, "Create show");
    type_in(&mut harness, "Title of the new episode", "Pilot");
    click(&mut harness, "Create episode");
    record(state(&mut harness), false);
    let s = state(&mut harness);
    for (name, camera) in [("Host", "a"), ("Guest 1", "b")] {
        // Nothing that could be played, which is a problem of the film and not of the take.
        std::fs::write(s.episodes[0].begin_film(name, camera).unwrap(), "x").unwrap();
    }
    s.show_take(Some(1));
    s.room = Room::Edit;
    harness.run_steps(6);
    let seen = |h: &mut Harness<'static, Option<View>>, at| state(h).current().unwrap().seen(at).unwrap().to_owned();
    // An error that appears during a click must not swallow it.
    state(&mut harness).screens.clear();
    state(&mut harness).go_to(2.0);
    click(&mut harness, "Show Guest 1");
    assert_eq!([1.0, 3.0].map(|t| seen(&mut harness, t)), ["a", "b"]);
    harness.get_by_label("Who is seen: 1 changes");
    // Already on: nothing happens. Then only one camera, and back.
    click(&mut harness, "Show Guest 1");
    click(&mut harness, "Only one camera");
    assert_eq!(seen(&mut harness, 3.0), "a");
    state(&mut harness).undo();
    assert_eq!(seen(&mut harness, 3.0), "b");
    // Outlines come from another thread.
    for _ in 0..200 {
        if !state(&mut harness).outlines.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        harness.run_steps(1);
    }
    click(&mut harness, "Follow who talks");
    assert!(state(&mut harness).news.as_ref().is_none_or(|n| !n.bad));
    state(&mut harness).room = Room::Plan;
    harness.run_steps(2);
    assert!(state(&mut harness).screens.is_empty(), "files are closed again");
    std::fs::remove_dir_all(folder).unwrap();
}

/// Makes the MP3 and the video of the last show in a folder, to look at: `FILM=folder cargo test --release -p podbooth-app film_it -- --ignored`
#[test]
#[ignore = "needs a folder with a take that has films"]
fn film_it() {
    let mut state = State::new(std::env::var_os("FILM").unwrap().into());
    let wait = || std::thread::sleep(std::time::Duration::from_millis(5));
    state.make_mp3();
    while state.finishing.is_some() {
        state.update(0.01);
        wait();
    }
    assert!(state.has_export(), "{:?}", state.news.map(|n| n.text));
    let begun = std::time::Instant::now();
    state.make_movie(podbooth_core::Format::Full);
    assert!(state.shooting.is_some());
    while state.shooting.is_some() {
        state.update(0.01);
        wait();
    }
    println!("{:?} in {:.1} s", state.movie, begun.elapsed().as_secs_f64());
    assert!(state.has_movie(podbooth_core::Format::Full), "{:?}", state.news.map(|n| n.text));
}

/// Publishes the last show of a folder with its saved settings, as the button does. `ACCEPT` is the fingerprint of a new server:
/// `PUBLISH=folder cargo test --release -p podbooth-app publish_it -- --ignored --nocapture`
#[test]
#[ignore = "sends an episode to a real server"]
fn publish_it() {
    let mut state = State::new(std::env::var_os("PUBLISH").unwrap().into());
    // Once it worked, the keychain has it.
    state.secret.0 = std::env::var("PASSWORD").unwrap_or_default();
    let begun = std::time::Instant::now();
    let mut said = "";
    state.publish(std::env::var("ACCEPT").ok());
    while state.plan.is_some() {
        state.update(0.01);
        let now = match (&state.finishing, &state.shooting, &state.sending) {
            (Some(_), ..) => "the MP3",
            (_, Some(_), _) => "the video",
            (.., Some(_)) => "the server",
            _ => said,
        };
        if now != said {
            println!("{:5.1} s: {now}", begun.elapsed().as_secs_f64());
            said = now;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    println!("{:5.1} s: {:?}", begun.elapsed().as_secs_f64(), state.news.as_ref().map(|n| &n.text));
    println!("question {:?}, public {:?}", state.question, state.public);
    assert!(state.news.is_some_and(|n| !n.bad));
}

/// Beeps in the sound and flashes in the pictures, at every full second. ffmpeg is not part of the app, so without it
/// this test says nothing.
#[cfg(target_os = "macos")]
#[test]
fn a_video_is_in_step_with_its_sound() {
    use std::process::Command;
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        return;
    }
    let folder = folder("movie");
    let mut state = State::new(folder.clone());
    state.new_show = Some(podbooth_core::ShowInfo { title: "S".into(), ..Default::default() });
    state.create_show();
    state.new_episode = Some("E".into());
    state.create_episode();
    const RATE: i32 = 48_000;
    let episode = &mut state.episodes[0];
    let take = episode.begin_take(RATE as u32, &["Host".into()]).unwrap().clone();
    let mut writer = TakeWriter::create(&episode.paths(&take)[0], 1, RATE as u32).unwrap();
    let beep = |i: i32| if i % RATE < RATE / 10 && i >= RATE { ((f64::from(i) * 0.13).sin() * 2_000_000.0) as i32 } else { 0 };
    writer.write(&(0..RATE * 12).map(beep).collect::<Vec<_>>()).unwrap();
    writer.finish().unwrap();
    // The first camera was early and is black, the second was late and is gray.
    for (name, at, color) in [("Host", -0.1, "black"), ("Guest", 0.2, "0x606060")] {
        let path = episode.begin_film(name, name).unwrap();
        let flash = format!("drawbox=color=white:t=fill:enable='lt(mod(t+10.001+{at},1),0.1)'");
        let source = format!("color={color}:s=640x360:r=30:d=12.5,{flash}");
        let args = ["-v", "error", "-f", "lavfi", "-i", &source, "-c:v", "h264_videotoolbox", "-b:v", "3M"];
        assert!(Command::new("ffmpeg").args(args).arg(&path).status().unwrap().success());
        let film = episode.info.takes[0].films.last_mut().unwrap();
        (film.at, film.seconds) = (at, 12.4);
    }
    let take = episode.info.takes.last_mut().unwrap();
    (take.frames, take.complete) = (RATE as u64 * 12, true);
    take.look_at(5.5, "Guest");
    assert!(take.cut((7.3, 9.1)));
    state.show_take(Some(1));
    state.make_movie(podbooth_core::Format::Full);
    let begun = std::time::Instant::now();
    while state.shooting.is_some() && begun.elapsed().as_secs() < 60 {
        state.update(0.01);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(state.has_movie(podbooth_core::Format::Full), "{:?}", state.news.map(|n| n.text));
    let path = state.episodes[0].movie(podbooth_core::Format::Full);
    let raw = |args: &[&str]| Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&path).args(args).output().unwrap().stdout;
    let sound = raw(&["-vn", "-ac", "1", "-ar", "48000", "-f", "s16le", "-"]);
    let sound: Vec<i16> = sound.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    let light = raw(&["-an", "-vf", "scale=1:1,format=gray", "-f", "rawvideo", "-"]);
    assert_eq!((sound.len() as f64 / 48_000.0 * 10.0).round(), 102.0);
    assert_eq!(light.len(), 306, "10.2 s with 30 pictures each");
    let mut beeps = Vec::new();
    for (i, s) in sound.iter().enumerate() {
        if s.abs() > 1500 && beeps.last().is_none_or(|b| i as f64 / 48_000.0 - b > 0.3) {
            beeps.push(i as f64 / 48_000.0);
        }
    }
    let flash = |i: &usize| light[*i] > 180 && light[i - 1] <= 180;
    let flashes: Vec<f64> = (1..light.len()).filter(flash).map(|i| i as f64 / 30.0).collect();
    println!("beeps {beeps:.3?}\nflashes {flashes:.3?}");
    // Seconds 8 and 9 were cut out.
    assert_eq!((beeps.len(), flashes.len()), (9, 9));
    for (beep, flash) in beeps.iter().zip(&flashes) {
        assert!((flash - beep).abs() < 0.04, "beep at {beep:.3}, flash at {flash:.3}");
    }
    // Which camera is seen, between flashes.
    assert!(light[75] < 40 && (80..140).contains(&light[200]), "{} {}", light[75], light[200]);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn the_web_server_starts_from_the_settings() {
    let at = folder("studio");
    let mut harness = window(&at, 1180.0, 760.0);
    click(&mut harness, "Preferences");
    click(&mut harness, "Web server");
    assert!(harness.query_by_label("Web server on").is_none(), "it needs a password first");
    let field = harness.get_by_role_and_label(Role::PasswordInput, "Admin password");
    field.focus();
    field.type_text("a long enough one");
    harness.run_steps(3);
    click(&mut harness, "Save password");
    click(&mut harness, "Web server on");
    harness.get_by_label_contains("Running at http://localhost:");
    let port = state(&mut harness).studio.port().unwrap();
    // Another test may take the port as soon as it is free, so we look at who answers.
    let ours = || {
        use std::io::{Read, Write};
        let Ok(mut line) = std::net::TcpStream::connect(("127.0.0.1", port)) else { return false };
        line.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let _ = write!(line, "GET /admin HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
        let mut answer = Vec::new();
        let _ = line.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).to_lowercase().contains("/admin/login")
    };
    assert!(ours());
    click(&mut harness, "Web server on");
    assert!(harness.query_by_label_contains("Running at").is_none());
    assert!(!ours(), "it still runs");
    drop(harness);
    std::fs::remove_dir_all(at).unwrap();
}

#[test]
fn preferences_are_found_kept_and_do_something() {
    use crate::prefs::Page;
    let (at, other) = (folder("prefs"), folder("prefs-other"));
    std::fs::create_dir_all(&other).unwrap();
    for (width, height) in [(640.0, 480.0), (1000.0, 700.0), (1500.0, 900.0)] {
        let mut w = window(&at, width, height);
        click(&mut w, "Preferences");
        for page in Page::ALL {
            click(&mut w, page.label());
            assert_eq!(state(&mut w).prefs.page(), Some(page));
            let done = w.get_by_label("Done").rect();
            assert!(done.min.y > 0.0 && done.max.y <= height, "Done is at {done:?} at {height}");
        }
        click(&mut w, "Done");
        assert!(!state(&mut w).prefs.is_open());
    }
    let mut w = window(&at, 1180.0, 760.0);
    type_in(&mut w, "Name of the show", "Here");
    click(&mut w, "Create show");
    state(&mut w).prefs.open_at(Page::General);
    w.run_steps(3);
    click(&mut w, "Reduce motion");
    click(&mut w, "Teleprompter");
    click(&mut w, "Rolls with the recording");
    // Another folder: the show from before is not there, and a new one goes there.
    state(&mut w).choose_library(Some(other.clone()));
    assert!(state(&mut w).show().is_none() && state(&mut w).episodes.is_empty());
    click(&mut w, "Done");
    type_in(&mut w, "Name of the show", "There");
    click(&mut w, "Create show");
    assert!(state(&mut w).show().unwrap().folder.starts_with(&other));
    state(&mut w).choose_output(Some("coreaudio:gone".into()));
    state(&mut w).close();
    drop(w);
    let mut w = window(&at, 1180.0, 760.0);
    let settings = state(&mut w).settings.clone();
    assert!(settings.still && !settings.prompter.along && !settings.check_updates);
    assert_eq!(state(&mut w).output().as_deref(), Some("coreaudio:gone"));
    assert_eq!(state(&mut w).show().unwrap().info.title, "There");
    state(&mut w).choose_library(None);
    assert_eq!(state(&mut w).show().unwrap().info.title, "Here", "nothing was moved");
    drop(w);
    for folder in [at, other] {
        std::fs::remove_dir_all(folder).unwrap();
    }
}

/// Runs both windows until something is true.
fn until(what: &str, both: &mut [&mut Harness<'static, Option<View>>; 2], mut look: impl FnMut(&mut State, &mut State) -> bool) {
    for _ in 0..1500 {
        let [a, b] = both;
        a.run_steps(1);
        b.run_steps(1);
        if look(state(a), state(b)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("never happened: {what}");
}

/// The hostmaster with an episode, and a co-host, who know each other.
fn two_booths(here: &std::path::Path, there: &std::path::Path) -> [Harness<'static, Option<View>>; 2] {
    let (mut host, mut alex) = (window(here, 1180.0, 760.0), window(there, 1180.0, 760.0));
    type_in(&mut host, "Name of the show", "Friday Night Talk");
    click(&mut host, "Create show");
    type_in(&mut host, "Title of the new episode", "Pilot");
    click(&mut host, "Create episode");
    for (w, name, role) in [(&mut host, "Main studio", "I am the hostmaster"), (&mut alex, "Laptop of Alex", "I am a co-host")] {
        click(w, "Preferences");
        click(w, "PodCasterNet");
        state(w).booths.net.set(|c| c.name = name.into());
        click(w, role);
        click(w, "PodCasterNet on");
        assert_eq!(state(w).booths.net.problem, None);
    }
    let port = state(&mut alex).booths.net.port().unwrap();
    state(&mut host).booths.net.connect_to(&format!("127.0.0.1:{port}")).unwrap();
    until("both ask", &mut [&mut host, &mut alex], |a, b| a.booths.net.pairing().is_some() && b.booths.net.pairing().is_some());
    let code = state(&mut host).booths.net.pairing().unwrap().code;
    for w in [&mut host, &mut alex] {
        w.run_steps(3);
        w.get_by_label(&code);
        click(w, "Same number");
    }
    until("they know each other", &mut [&mut host, &mut alex], |a, b| {
        a.booths.paired().len() == 1 && b.booths.net.hostmaster().is_some()
    });
    [host, alex]
}

#[test]
fn a_cohost_reads_on_their_own_podbooth() {
    use crate::prompter::{BOOTH, Tally, WINDOW};
    let (here, there) = (folder("host"), folder("cohost"));
    let [mut host, mut alex] = two_booths(&here, &there);
    host.run_steps(3);
    host.get_by_label("Laptop of Alex");
    click(&mut host, "Who sits at Laptop of Alex");
    click(&mut host, "Someone new");
    let people = state(&mut host).settings.prompter.people.clone();
    assert_eq!((people.len(), people[0].screen.as_str(), people[1].screen.starts_with(BOOTH)), (2, WINDOW, true));
    until("Alex knows who they are", &mut [&mut host, &mut alex], |_, b| {
        b.booths.net.part().is_some_and(|p| p.desk.person == "Person 2")
    });
    alex.run_steps(3);
    alex.get_by_label_contains("You are Person 2");

    // The script arrives when the teleprompter is turned on, opens by itself, and rolls along.
    let script = "Person 1: Good evening.\nPerson 2: Hello from my own computer.\n".repeat(40);
    state(&mut host).episodes[0].info.script = script;
    state(&mut host).prompter.on = true;
    until("the script is there", &mut [&mut host, &mut alex], |_, b| b.prompter.on && b.prompter.left() > 1.0);
    let lines = crate::prompter::lock(&state(&mut alex).prompter.seats[0].board).lines.clone();
    assert!(lines[0].other && !lines[1].other, "{:?}", &lines[..2]);
    state(&mut host).prompter.play(true);
    state(&mut host).prompter.step(8.0);
    until("both are at the same place", &mut [&mut host, &mut alex], |a, b| {
        let (a, b) = (a.prompter.clock(1).unwrap(), b.prompter.clock(0).unwrap());
        a.1 && b.1 && a.0 > 1.0 && (a.0 - b.0).abs() < 0.2
    });
    // Alex's own settings stay as they were, and it ends with the hostmaster's.
    assert_eq!(state(&mut alex).settings.prompter.people.len(), 1);
    assert_eq!(state(&mut alex).settings.prompter.people[0].name, "Person 1");
    // The rundown: Alex is next, then on, and sees the same clock.
    let segment = |title: &str, seconds, who| podbooth_core::Segment { title: title.into(), seconds, who };
    state(&mut host).episodes[0].info.rundown = vec![segment("Opening", 60.0, Some(1)), segment("Guest", 600.0, Some(2))];
    state(&mut host).start_rundown();
    let light = |s: &State| crate::prompter::lock(&s.prompter.seats[0].board).light.clone();
    until("Alex is next", &mut [&mut host, &mut alex], |_, b| {
        light(b).is_some_and(|l| l.tally == Tally::Next && l.segment == "Opening")
    });
    let left = [light(state(&mut host)).unwrap().left(), light(state(&mut alex)).unwrap().left()];
    // A busy computer needs a moment to pass it on.
    assert!((left[0] - left[1]).abs() < 1.0 && left[0] < 60.0, "{left:?}");
    state(&mut host).go_segment(true);
    until("Alex is on", &mut [&mut host, &mut alex], |_, b| {
        light(b).is_some_and(|l| l.tally == Tally::On && l.segment == "Guest")
    });
    assert_eq!(light(state(&mut host)).unwrap().tally, Tally::Off);
    state(&mut host).end_rundown();
    until("the light is off", &mut [&mut host, &mut alex], |_, b| light(b).is_none());
    // A cue, large on Alex's screen for a few seconds, and not on the other one.
    click(&mut host, "Done");
    click(&mut alex, "Done");
    click(&mut host, "Backstage");
    state(&mut host).prompter.cue_to = Some(2);
    host.run_steps(2);
    click(&mut host, "Wrap up");
    until("the cue is there", &mut [&mut host, &mut alex], |_, b| {
        crate::prompter::lock(&b.prompter.seats[0].board).cue.as_deref() == Some("Wrap up")
    });
    alex.run_steps(3);
    alex.get_by_label("Wrap up");
    assert_eq!(crate::prompter::lock(&state(&mut host).prompter.seats[0].board).cue, None);
    // Chat: counted until somebody looks.
    type_in(&mut host, "Message", "Two minutes left");
    click(&mut host, "Send");
    until("it is counted", &mut [&mut host, &mut alex], |_, b| b.backstage.unread(&b.booths) == 1);
    alex.run_steps(3);
    click(&mut alex, "Backstage (1)");
    alex.get_by_label("Two minutes left");
    alex.get_by_label("Main studio");
    type_in(&mut alex, "Message", "Got it");
    alex.key_press(egui::Key::Enter);
    until("the answer is there", &mut [&mut host, &mut alex], |a, _| a.booths.net.chat().0.len() == 2);
    host.run_steps(3);
    host.get_by_label("Got it");
    let name = &state(&mut host).booths.net.chat().0[1].name.clone();
    assert_eq!(name, "Person 2");
    until("the cue is over", &mut [&mut host, &mut alex], |_, b| b.booths.cue().is_none());
    state(&mut host).prompter.on = false;
    until("it is closed again", &mut [&mut host, &mut alex], |_, b| !b.prompter.on && b.booths.guest.is_none());
    drop((host, alex));
    for at in [here, there] {
        std::fs::remove_dir_all(at).unwrap();
    }
}

/// Without microphones and headphones, which tests leave alone.
#[test]
fn voices_go_on_when_both_want_it() {
    let (here, there) = (folder("live-host"), folder("live-cohost"));
    let [mut host, mut alex] = two_booths(&here, &there);
    for w in [&mut host, &mut alex] {
        click(w, "Done");
        click(w, "Backstage");
    }
    click(&mut host, "Live voice");
    host.get_by_label_contains("Waiting for co-hosts");
    assert!(!state(&mut host).live.on() && !state(&mut alex).live.on());
    click(&mut alex, "Live voice");
    until("both are on", &mut [&mut host, &mut alex], |a, b| a.live.on() && b.live.on());
    host.run_steps(3);
    alex.run_steps(3);
    for w in [&host, &alex] {
        assert!(w.query_all_by_label("Live voice").count() == 2, "the box, and the word at the top");
        w.get_by_label("Hold to cough");
    }
    assert!(alex.query_by_label("Talk to all co-hosts").is_none());
    // Held, and let go of.
    host.key_down(egui::Key::C);
    host.run_steps(2);
    host.get_by_label("Mic off");
    host.key_up(egui::Key::C);
    host.run_steps(2);
    assert!(host.query_by_label("Mic off").is_none());
    host.key_down(egui::Key::T);
    until("Alex is told", &mut [&mut host, &mut alex], |_, b| b.live.word() == Some(("In your ear", false)));
    host.key_up(egui::Key::T);
    until("it is over", &mut [&mut host, &mut alex], |_, b| b.live.word() == Some(("Live voice", true)));
    // Only who sits somewhere gets told that they are muted.
    let id = state(&mut host).booths.paired()[0].id.clone();
    state(&mut host).settings.prompter.add();
    state(&mut host).settings.prompter.seat(1, &format!("{}{id}", crate::prompter::BOOTH));
    host.run_steps(2);
    click(&mut host, "Mute Person 2");
    until("Alex is muted", &mut [&mut host, &mut alex], |_, b| b.live.word() == Some(("Mic off", false)));
    alex.run_steps(3);
    alex.get_by_label_contains("turned your microphone off");
    click(&mut host, "Mute Person 2");
    until("Alex is back", &mut [&mut host, &mut alex], |_, b| b.live.word() == Some(("Live voice", true)));
    state(&mut alex).booths.net.set_voice(false);
    until("both are off", &mut [&mut host, &mut alex], |a, b| !a.live.on() && !b.live.on());
    drop((host, alex));
    for at in [here, there] {
        std::fs::remove_dir_all(at).unwrap();
    }
}

#[test]
fn the_recording_of_a_cohost_is_lined_up() {
    let (here, there) = (folder("joint-host"), folder("joint-cohost"));
    let [mut host, mut alex] = two_booths(&here, &there);
    let other = state(&mut host).booths.paired()[0].id.clone();
    let main = state(&mut alex).booths.net.host().unwrap();
    // A click at 103 seconds of the hostmaster's clock. Alex began 1.25 seconds later, with another sample rate.
    let record = |state: &mut State, rate: u32, began: f64, joint: podbooth_core::Joint, name: &str| {
        let episode = &mut state.episodes[0];
        let take = episode.begin_take(rate, &[name.into()]).unwrap().clone();
        let mut writer = TakeWriter::create(&episode.paths(&take)[0], 1, rate).unwrap();
        let click = ((103.0 - began) * f64::from(rate)).round() as usize;
        let sound: Vec<i32> = (0..rate as usize * 6).map(|i| if i.abs_diff(click) < 20 { 4_000_000 } else { 0 }).collect();
        writer.write(&sound).unwrap();
        writer.finish().unwrap();
        let take = episode.info.takes.last_mut().unwrap();
        // A cough one second after the beginning.
        take.tracks[0].voice.hushed = vec![(1.0, 1.5)];
        (take.frames, take.complete, take.joint) = (u64::from(rate) * 6, true, Some(podbooth_core::Joint { began, ..joint }));
        state.joint_done(1, None);
        state.show_take(Some(1));
    };
    let joint = podbooth_core::Joint { recording: "one".into(), ..Default::default() };
    let muted = [(other.clone(), vec![(4.0, 4.5)])].into();
    let others = [(other, "Alex".to_owned())].into();
    record(state(&mut host), 48_000, 100.0, podbooth_core::Joint { others, muted, ..joint.clone() }, "Kim");
    state(&mut host).room = Room::Edit;
    host.run_steps(3);
    host.get_by_label_contains("Still to come: Alex");
    // Alex's PodBooth has an episode of the same name, made for this.
    state(&mut alex).sit_down("Friday Night Talk", "Pilot").unwrap();
    record(state(&mut alex), 44_100, 101.25, podbooth_core::Joint { host: main, ..joint }, "Host");
    until("it is there", &mut [&mut host, &mut alex], |a, _| a.episodes[0].info.takes[0].tracks.len() == 2);
    host.run_steps(3);
    assert!(host.query_by_label_contains("Still to come").is_none());
    let state = state(&mut host);
    let episode = &state.episodes[0];
    let take = &episode.info.takes[0];
    assert_eq!((take.tracks[1].name.as_str(), take.seconds()), ("Alex", 6.0));
    assert_eq!(take.tracks[1].voice.hushed, [(2.25, 2.75), (4.0, 4.5)], "Alex's cough on our clock, and when we muted them");
    for path in episode.paths(take) {
        let (mut reader, mut sound) = (podbooth_codecs::TakeReader::open(&path).unwrap(), Vec::new());
        assert_eq!((reader.rate, reader.frames), (48_000, 48_000 * 6));
        reader.read(48_000 * 6, &mut sound).unwrap();
        let loud: Vec<usize> = sound.iter().enumerate().filter(|(_, s)| s.abs() > 0.24).map(|(i, _)| i).collect();
        let middle = (loud[0] + loud[loud.len() - 1]) / 2;
        assert!(middle.abs_diff(48_000 * 3) <= 2, "{}: {middle}", path.display());
    }
    let left: Vec<_> = std::fs::read_dir(&episode.folder).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert!(left.iter().all(|f| !f.to_string_lossy().contains("incoming")), "{left:?}");
    // It stays away from what comes again, and is saved.
    let saved = podbooth_core::Show::all(&state.library()).0[0].episodes().0[0].info.takes[0].tracks.len();
    assert_eq!(saved, 2);
    drop((host, alex));
    for at in [here, there] {
        std::fs::remove_dir_all(at).unwrap();
    }
}

#[test]
fn a_show_runs_by_its_rundown() {
    let at = folder("rundown");
    let mut w = window(&at, 1180.0, 900.0);
    type_in(&mut w, "Name of the show", "Friday Night Talk");
    click(&mut w, "Create show");
    type_in(&mut w, "Title of the new episode", "Pilot");
    click(&mut w, "Create episode");
    click(&mut w, "Rundown");
    for (i, title) in ["Opening", "News", "Goodbye"].into_iter().enumerate() {
        click(&mut w, "Add segment");
        type_in(&mut w, &format!("Title of segment {}", i + 1), title);
    }
    click(&mut w, "Down segment 1");
    click(&mut w, "Remove segment 3");
    let titles = |s: &State| s.episodes[0].info.rundown.iter().map(|s| s.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(state(&mut w)), ["News", "Opening"]);

    // News slide in behind what is being read, and that stays where it is.
    let script: Vec<String> = (1..=30).map(|n| format!("Sentence {n}.")).collect();
    let s = state(&mut w);
    s.episodes[0].info.script = script.join("\n");
    s.prompter.on = true;
    w.run_steps(3);
    let s = state(&mut w);
    crate::prompter::lock(&s.prompter.seats[0].board).move_to(12.0, false);
    s.start_rundown();
    s.room = Room::Record;
    w.run_steps(3);
    type_in(&mut w, "Breaking news", "It is snowing");
    click(&mut w, "Into the scripts");
    w.run_steps(3);
    let s = state(&mut w);
    let board = crate::prompter::lock(&s.prompter.seats[0].board).clone();
    assert_eq!(board.scroll.now(), 12.0);
    assert_eq!((board.lines[13].words.as_str(), board.lines[13].news), ("BREAKING: It is snowing", true));
    assert_eq!(board.lines[14].words, script[13]);
    assert_eq!(titles(s), ["News", "Breaking: It is snowing", "Opening"]);
    click(&mut w, "Next segment (N)");
    w.get_by_label("Breaking: It is snowing");
    w.get_by_label_contains("Next: Opening");
    w.get_by_label_contains("early");
    click(&mut w, "Stop the clock");
    assert!(!state(&mut w).rundown_runs());
    drop(w);
    std::fs::remove_dir_all(at).unwrap();
}

/// Answers like Ollama, and keeps what the model got to read.
fn ollama() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = heard.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut first, mut length) = (String::new(), 0);
            reader.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let answer = match first.split(' ').nth(1).unwrap() {
                "/api/tags" => r#"{"models":[{"name":"cohost-morgan:latest"},{"name":"nomic-embed-text:latest"}]}"#.to_owned(),
                "/api/show" => r#"{"system":"You are Morgan Ellis, a music journalist."}"#.to_owned(),
                "/api/chat" => {
                    let mut heard = kept.lock().unwrap();
                    heard.push(String::from_utf8(body).unwrap());
                    format!(r#"{{"message":{{"role":"assistant","content":"Morgan: Answer {}."}}}}"#, heard.len())
                }
                _ => "{}".to_owned(),
            };
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", answer.len());
            stream.write_all((head + &answer).as_bytes()).unwrap();
        }
    });
    (address, heard)
}

#[test]
fn an_ai_sits_in_the_show() {
    use crate::prefs::Page;
    let (here, there) = (folder("ai-host"), folder("ai-cohost"));
    let [mut host, mut alex] = two_booths(&here, &there);
    let (address, heard) = ollama();
    state(&mut host).episodes[0].info.script = "Tonight we talk about barns.".into();
    // Written before it came: not for it.
    state(&mut host).booths.net.say(None, "Morgan is not here yet");
    state(&mut host).settings.ai.address = address;
    state(&mut host).prefs.open_at(Page::Ai);
    until("the models are there", &mut [&mut host, &mut alex], |a, _| !a.cohost.waits());
    host.run_steps(3);
    host.get_by_role_and_label(Role::ComboBox, "Character").click();
    host.run_steps(4);
    assert!(host.query_by_label_contains("nomic").is_none(), "that one can't talk");
    click(&mut host, "cohost-morgan");
    click(&mut host, "AI co-host in the show");
    until("it is ready", &mut [&mut host, &mut alex], |a, _| a.cohost.is_ready());
    host.run_steps(3);
    host.get_by_label_contains("Morgan is in the show");
    until("Alex sees it", &mut [&mut host, &mut alex], |_, b| b.booths.net.people().iter().any(|p| p.name == "Morgan (AI)"));
    click(&mut host, "Done");

    // Spoken to by a co-host, and not when somebody says something else.
    state(&mut alex).booths.net.say(None, "Nice weather");
    state(&mut alex).booths.net.say(None, "Morgan, do you like barns?");
    until("it answers", &mut [&mut host, &mut alex], |_, b| {
        b.booths.net.chat().0.iter().any(|m| m.name == "Morgan (AI)" && m.text == "Answer 1.")
    });
    let first = heard.lock().unwrap()[0].clone();
    for part in
        ["You are Morgan Ellis", "Friday Night Talk", "Pilot", "Tonight we talk about barns.", "Laptop of Alex: Nice weather"]
    {
        assert!(first.contains(part), "{part} is missing in {first}");
    }

    // Privately: the answer goes to Alex alone, and stays out of what others are told.
    state(&mut alex).booths.net.say(Some("ai".into()), "I forgot my text");
    until("a private answer", &mut [&mut host, &mut alex], |_, b| {
        b.booths.net.chat().0.iter().any(|m| m.text == "Answer 2." && m.to.is_some())
    });
    assert!(state(&mut host).booths.net.chat().0.iter().all(|m| m.text != "Answer 2." && !m.text.contains("forgot")));
    assert!(state(&mut host).episodes[0].info.ai.is_empty(), "nothing was recorded");
    state(&mut host).booths.net.say(None, "And now, morgan?");
    until("everyone reads it", &mut [&mut host, &mut alex], |a, b| {
        [a, b].iter().all(|s| s.booths.net.chat().0.iter().any(|m| m.text == "Answer 3."))
    });
    let asked = heard.lock().unwrap().clone();
    assert!(asked.len() == 3 && asked[1].contains("forgot") && !asked[2].contains("forgot") && !asked[2].contains("Answer 2"));
    // Without a microphone there is no recording, so it only looks like one for this answer.
    let format = podbooth_audio::InputFormat {
        device: "Test".into(),
        id: "test".into(),
        format: "i32".into(),
        rate: 48_000,
        channels: 1,
        inputs: 1,
    };
    let now = state(&mut host);
    now.recorder = Recorder::Recording(format);
    now.answered("Answer 4.", None, "Morgan");
    now.answered("Answer 5.", None, "Morgan");
    now.recorder = Recorder::Off;
    assert_eq!(now.episodes[0].info.ai, ["Morgan"]);
    let info = &state(&mut host).episodes[0].info;
    assert!(info.public_notes().ends_with("Morgan, who helped with this episode, is an AI."));
    host.run_steps(3);
    host.get_by_label_contains("Listeners also read: Morgan");

    // Gone again, for everyone.
    state(&mut host).settings.ai.on = false;
    until("it left", &mut [&mut host, &mut alex], |_, b| b.booths.net.people().iter().all(|p| !p.name.contains("(AI)")));
    drop((host, alex));
    for at in [here, there] {
        std::fs::remove_dir_all(at).unwrap();
    }
}
