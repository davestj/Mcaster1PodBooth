// SPDX-License-Identifier: GPL-3.0-or-later
//! Several booths on this computer, which only talk to 127.0.0.1.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use podbooth_net::{Desk, Link, Net, Role, Roll};

struct Booth {
    net: Net,
    folder: PathBuf,
}

impl Drop for Booth {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn booth(name: &str, role: Role) -> Booth {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("podbooth-net-{}-{count}", std::process::id()));
    let mut net = Net::new(&folder, true);
    net.set(|c| (c.on, c.name, c.role) = (true, name.to_owned(), role));
    assert_eq!(net.problem, None);
    Booth { net, folder }
}

fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "never happened: {what}");
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn address(booth: &Booth) -> String {
    format!("127.0.0.1:{}", booth.net.port().unwrap())
}

fn link(host: &Booth, name: &str) -> Option<Link> {
    host.net.booths().into_iter().find(|b| b.name == name && b.paired).map(|b| b.link)
}

fn id(host: &Booth, name: &str) -> String {
    host.net.booths().into_iter().find(|b| b.name == name).unwrap().id
}

fn pair(host: &Booth, guest: &Booth) {
    host.net.connect_to(&address(guest)).unwrap();
    let (ours, theirs) = until("both show a number", || Some((host.net.pairing()?, guest.net.pairing()?)));
    assert_eq!(ours.code, theirs.code);
    guest.net.answer(true);
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        host.net.config().peers.iter().all(|p| p.name != theirs.name) && guest.net.config().peers.is_empty(),
        "one yes is not enough"
    );
    host.net.answer(true);
    let name = guest.net.config().name;
    until("they are connected", || (link(host, &name) == Some(Link::Connected)).then_some(()));
    until("the question is gone", || (host.net.pairing().is_none() && guest.net.pairing().is_none()).then_some(()));
}

fn desk(person: &str, script: &str) -> Desk {
    Desk { person: person.into(), script: Some(script.into()), speed: 130.0, size: 5.5, ..Desk::default() }
}

#[test]
fn everyone_gets_their_own_script_and_keeps_it_when_the_connection_breaks() {
    let mut host = booth("Main", Role::Hostmaster);
    let (alex, mut lee) = (booth("Alex", Role::Cohost), booth("Lee", Role::Cohost));
    pair(&host, &alex);
    pair(&host, &lee);
    let (k, l) = (id(&host, "Alex"), id(&host, "Lee"));
    host.net.share(vec![
        (k.clone(), desk("Alex S", "Hello"), Roll::new(3.0, true)),
        (l.clone(), desk("Lee T", "Bye"), Roll::new(0.0, false)),
    ]);
    let part = until("Alex has a script", || alex.net.part().filter(|p| p.roll.run));
    assert_eq!(
        (part.desk.person.as_str(), part.desk.script.as_deref(), part.hostmaster.as_str()),
        ("Alex S", Some("Hello"), "Main")
    );
    assert!((3.0..4.0).contains(&part.roll.now()), "{}", part.roll.now());
    let part = until("Lee has a script", || lee.net.part());
    assert_eq!((part.desk.script.as_deref(), part.roll.run), (Some("Bye"), false));
    assert_eq!(alex.net.hostmaster().as_deref(), Some("Main"));

    // Lee's PodBooth is closed and opened again: nobody has to do anything.
    lee.net.restart();
    assert_eq!(lee.net.part(), None);
    until("Lee is back", || lee.net.part().filter(|p| !p.lost));
    // The hostmaster's computer fails. The script goes on, and then it is the same show again.
    let before = alex.net.part().unwrap().roll.now();
    host.net.restart();
    until("Alex sees it", || alex.net.part().filter(|p| p.lost));
    let part = alex.net.part().unwrap();
    assert!(part.roll.run && part.roll.now() > before);
    until("Alex is connected again", || (link(&host, "Alex") == Some(Link::Connected)).then_some(()));
    host.net.share(vec![(k.clone(), desk("Alex S", "News"), Roll::new(0.0, false))]);
    until("Alex has the new one", || alex.net.part().filter(|p| !p.lost && p.desk.script.as_deref() == Some("News")));
    // Without a person there is no part, and who is forgotten is out.
    host.net.share(Vec::new());
    until("Alex is free", || alex.net.part().is_none().then_some(()));
    host.net.forget(&k);
    until("Alex is out", || alex.net.hostmaster().is_none().then_some(()));
    assert!(link(&host, "Alex").is_none() && link(&host, "Lee").is_some());
}

#[test]
fn nobody_gets_in_without_two_people_agreeing() {
    let host = booth("Main", Role::Hostmaster);
    let alex = booth("Alex", Role::Cohost);
    host.net.connect_to(&address(&alex)).unwrap();
    until("both show a number", || Some((host.net.pairing()?, alex.net.pairing()?)));
    host.net.answer(true);
    alex.net.answer(false);
    let news = until("the hostmaster hears of it", || host.net.news().into_iter().find(|n| n.bad));
    assert!(news.text.contains("not paired"), "{}", news.text);
    assert!(host.net.config().peers.is_empty() && alex.net.config().peers.is_empty());
    // Asking again and again doesn't help.
    host.net.connect_to(&address(&alex)).unwrap();
    let news = until("it is refused", || host.net.news().into_iter().find(|n| n.bad));
    assert!(news.text.contains("can't be asked right now"), "{}", news.text);
    assert_eq!((host.net.pairing(), alex.net.pairing()), (None, None));
}

#[test]
fn a_show_has_one_hostmaster() {
    let (host, rival) = (booth("Main", Role::Hostmaster), booth("Rival", Role::Hostmaster));
    let alex = booth("Alex", Role::Cohost);
    pair(&host, &alex);
    for (to, why) in [(&host, "hostmaster too"), (&alex, "in another show")] {
        rival.net.connect_to(&address(to)).unwrap();
        let news = until("it is refused", || rival.net.news().into_iter().find(|n| n.bad));
        assert!(news.text.contains(why), "{}", news.text);
    }
    assert_eq!(link(&host, "Alex"), Some(Link::Connected));
}

#[test]
fn strangers_and_noise_are_turned_away() {
    use std::io::{Read, Write};
    let host = booth("Main", Role::Hostmaster);
    let mut alex = booth("Alex", Role::Cohost);
    pair(&host, &alex);
    // Somebody who speaks another language.
    let mut noise = std::net::TcpStream::connect(address(&alex)).unwrap();
    noise.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    noise.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    let mut answer = Vec::new();
    let _ = noise.read_to_end(&mut answer);
    assert!(!String::from_utf8_lossy(&answer).contains("Alex"));
    // Another computer at the address of Alex: its key is a different one, so it gets nothing.
    let port = alex.net.port().unwrap();
    alex.net.set(|c| c.on = false);
    let mut thief = booth("Thief", Role::Cohost);
    thief.net.set(|c| c.port = port);
    assert_eq!(thief.net.problem, None);
    host.net.share(vec![(id(&host, "Alex"), desk("Alex", "Secret"), Roll::new(0.0, false))]);
    until("the hostmaster notices", || {
        matches!(link(&host, "Alex"), Some(Link::Away(why)) if why.contains("Another PodBooth")).then_some(())
    });
    assert_eq!((thief.net.part(), thief.net.hostmaster()), (None, None));
}

/// Linux and the computers of GitHub don't pass announcements on inside one computer.
#[cfg(target_os = "macos")]
#[test]
fn they_find_each_other() {
    let host = booth("Main", Role::Hostmaster);
    let alex = booth("Alex's Mac", Role::Cohost);
    let found = until("Alex is in the list", || host.net.booths().into_iter().find(|b| b.name == "Alex's Mac"));
    assert_eq!((found.link, found.paired), (Link::New, false));
    until("the hostmaster is known as one", || {
        alex.net.booths().into_iter().find(|b| b.name == "Main" && b.link == Link::Hostmaster)
    });
    host.net.connect(&found.id);
    until("both show a number", || Some((host.net.pairing()?, alex.net.pairing()?)));
    drop(alex);
    until("Alex is gone", || host.net.booths().is_empty().then_some(()));
}

#[test]
fn everyone_talks_backstage_and_nothing_gets_lost() {
    let mut host = booth("Main", Role::Hostmaster);
    let (mut alex, lee) = (booth("Alex", Role::Cohost), booth("Lee", Role::Cohost));
    pair(&host, &alex);
    pair(&host, &lee);
    let texts = |b: &Booth| b.net.chat().0.into_iter().map(|m| format!("{}: {}", m.name, m.text)).collect::<Vec<_>>();
    let has = |b: &Booth, all: &[&str]| until(&format!("{all:?} at {}", b.net.config().name), || (texts(b) == all).then_some(()));
    host.net.share(vec![(id(&host, "Alex"), desk("Alex S", "Hello"), Roll::new(0.0, false))]);
    until("Lee knows who is who", || lee.net.people().iter().any(|m| m.name == "Alex S").then_some(()));
    assert!(lee.net.people().iter().all(|m| m.name != "Lee"));

    host.net.say(None, "Ready?");
    has(&alex, &["Main: Ready?"]);
    alex.net.say(None, "Ready!");
    for b in [&host, &alex, &lee] {
        has(b, &["Main: Ready?", "Alex S: Ready!"]);
    }
    until("nothing waits", || alex.net.chat().1.is_empty().then_some(()));
    // Lee writes to Alex alone. The hostmaster's window doesn't show it.
    let to = lee.net.people().into_iter().find(|m| m.name == "Alex S").unwrap().id;
    lee.net.say(Some(to), "Your mic is low");
    has(&alex, &["Main: Ready?", "Alex S: Ready!", "Lee: Your mic is low"]);
    assert_eq!(texts(&host).len(), 2);

    // While Alex is away both sides write, and then everything is there, once.
    alex.net.set(|c| c.on = false);
    host.net.say(None, "Where is Alex?");
    alex.net.set(|c| c.on = true);
    alex.net.say(None, "Back");
    has(&lee, &["Main: Ready?", "Alex S: Ready!", "Lee: Your mic is low", "Main: Where is Alex?", "Alex S: Back"]);
    has(&alex, &["Main: Ready?", "Alex S: Ready!", "Lee: Your mic is low", "Main: Where is Alex?", "Alex S: Back"]);
    // The network of the hostmaster starts again: the same log goes on.
    host.net.restart();
    host.net.say(None, "Three minutes");
    until("the last one is there", || texts(&lee).last().filter(|t| *t == "Main: Three minutes").map(|_| ()));
    assert_eq!((texts(&lee).len(), texts(&host).len()), (6, 5));
}
