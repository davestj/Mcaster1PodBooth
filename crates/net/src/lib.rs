// SPDX-License-Identifier: GPL-3.0-or-later
//! PodCasterNet: several PodBooths do one show. The hostmaster finds the others, and each gets its person and script.
#![forbid(unsafe_code)]

mod chat;
mod clock;
mod find;
mod key;
mod talk;
mod voice;
mod wire;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use chat::Chat;
pub use chat::{AI, Draft, LONGEST as LONGEST_MESSAGE, Member, Message};
pub use voice::{Packet, Voices};

const FILE: &str = "net.toml";
/// Letters in the name of a booth.
pub const LONGEST: usize = 40;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Runs the show. Connects to the others.
    Hostmaster,
    /// Waits for the hostmaster.
    #[default]
    Cohost,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub on: bool,
    /// What others see in their list.
    pub name: String,
    pub role: Role,
    /// 0 until one was found or chosen.
    pub port: u16,
    /// Stays inside this computer, for trying it out with two of them.
    pub here: bool,
    /// As a co-host: the hostmaster may start and stop our recording.
    pub allowed: bool,
    /// Our microphone goes to the others, and we hear them.
    pub voice: bool,
    /// Whose numbers were compared.
    pub peers: Vec<Peer>,
}

impl Default for Config {
    fn default() -> Self {
        let host = gethostname::gethostname().to_string_lossy().into_owned();
        let name = tidy(&host.split('.').next().unwrap_or_default().replace('-', " "));
        let name = if name.is_empty() { "PodBooth".to_owned() } else { name };
        Self { on: false, name, role: Role::default(), port: 0, here: false, allowed: false, voice: false, peers: Vec::new() }
    }
}

/// A booth that we know by its key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Peer {
    pub id: String,
    pub name: String,
    /// Where it was last.
    pub address: Option<SocketAddr>,
}

/// What one person gets from the hostmaster.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Desk {
    pub show: String,
    pub episode: String,
    /// Who sits there.
    pub person: String,
    /// While the teleprompter is on.
    pub script: Option<String>,
    /// Everyone in the show, as the script names them.
    pub all: Vec<String>,
    /// Words in a minute.
    pub speed: f32,
    /// Size of the letters, in percent of the width.
    pub size: f32,
    pub mirror: bool,
    pub on_air: bool,
    /// The screen tells whose it is.
    pub test: bool,
    /// Large on their screen, such as "Wrap up", for as long as it stands here.
    pub cue: String,
    /// The recording that runs now, or the last one that the hostmaster ended. Neither means: go on with what you do, as the
    /// hostmaster may just have been started again.
    pub record: Option<String>,
    pub stop: Option<String>,
    /// While the rundown runs.
    pub running: Option<Now>,
    /// The hostmaster turned their voice off.
    pub muted: bool,
}

/// The segment of the show that runs, as it concerns one person.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Now {
    pub segment: String,
    /// On the clock of the hostmaster.
    pub ends: f64,
    pub on: bool,
    pub next: bool,
}

/// Whether a co-host could be recorded, as their PodBooth sees it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ready {
    pub allowed: bool,
    pub problem: Option<String>,
    /// The microphone, and how loud it is, in a word.
    pub device: String,
    pub level: String,
    /// Time that fits on the disk.
    pub hours: Option<u32>,
    /// Which recording of the hostmaster runs there.
    pub recording: Option<String>,
    /// What can be fetched.
    pub offers: Vec<Offer>,
    /// They want to talk, and to hear the others.
    pub voice: bool,
}

impl Ready {
    /// What another PodBooth says may be anything.
    fn tidy(&mut self) {
        let short = |s: &mut String| *s = s.chars().filter(|c| !c.is_control()).take(120).collect();
        self.problem.iter_mut().chain([&mut self.device, &mut self.level]).for_each(short);
        self.offers.truncate(500);
        self.offers.retain(|o| o.began.is_finite() && o.ended.is_finite() && o.recording.len() <= 64 && o.file.len() <= 300);
        for offer in &mut self.offers {
            offer.hushed.truncate(1000);
            offer.hushed.retain(|(a, b)| a.is_finite() && b.is_finite() && a < b);
        }
    }
}

/// A file of a recording that was made together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub recording: String,
    pub file: String,
    pub size: u64,
    /// On the clock of the hostmaster, or 0.
    pub began: f64,
    pub ended: f64,
    /// What is not for the listeners, in seconds from its beginning: coughs, and words behind the scenes.
    #[serde(default)]
    pub hushed: Vec<podbooth_core::Span>,
}

/// A recording on its way to us.
#[derive(Debug, Clone, Default)]
pub struct Fetch {
    /// A new one takes the place of the last, which then ends.
    number: u64,
    pub done: u64,
    pub size: u64,
    /// Once it ended: why, if it isn't complete.
    pub result: Option<Result<(), String>>,
}

/// Where the script is, as a clock that runs by itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Roll {
    at: f64,
    pub run: bool,
    since: Instant,
}

impl Roll {
    pub fn new(at: f64, run: bool) -> Self {
        Self { at: if at.is_finite() { at.max(0.0) } else { 0.0 }, run, since: Instant::now() }
    }

    /// Seconds into the script.
    pub fn now(&self) -> f64 {
        self.at + if self.run { self.since.elapsed().as_secs_f64() } else { 0.0 }
    }

    /// The same clock, apart from rounding.
    fn agrees(&self, other: &Self) -> bool {
        self.run == other.run && (self.now() - other.now()).abs() < 0.05
    }
}

/// How a booth is doing, for the hostmaster.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    New,
    /// The other one is a hostmaster too.
    Hostmaster,
    Connecting,
    Connected,
    /// Known, but not connected. Tries again by itself.
    Away(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Booth {
    pub id: String,
    pub name: String,
    pub link: Link,
    pub paired: bool,
    /// While connected.
    pub ready: Option<Ready>,
}

/// Two people look at the same number.
#[derive(Debug, Clone, PartialEq)]
pub struct Pairing {
    pub name: String,
    pub code: String,
    /// We said yes, and wait for the other one.
    pub answered: bool,
}

/// What a co-host was given.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub hostmaster: String,
    /// The script goes on meanwhile.
    pub lost: bool,
    pub desk: Desk,
    pub roll: Roll,
}

pub struct News {
    pub text: String,
    pub bad: bool,
}

struct Found {
    full: String,
    name: String,
    hostmaster: bool,
    addresses: Vec<SocketAddr>,
}

/// A question to the person here.
struct Ask {
    pairing: Pairing,
    answer: Option<bool>,
}

type Wake = Box<dyn Fn() + Send + Sync>;

struct Inner {
    folder: PathBuf,
    me: String,
    config: Arc<Mutex<Config>>,
    found: Mutex<BTreeMap<String, Found>>,
    links: Mutex<BTreeMap<String, Link>>,
    desks: Mutex<BTreeMap<String, (Desk, Roll)>>,
    ready: Mutex<BTreeMap<String, Ready>>,
    /// As a co-host: how we are doing, and the time of the hostmaster.
    own: Mutex<Ready>,
    /// Where the files are that we offer, by recording and name.
    shelf: Mutex<Shelf>,
    fetch: Mutex<Fetch>,
    clock: Mutex<clock::Clock>,
    ask: Mutex<Option<Ask>>,
    /// When pairing last failed. No more questions for a while then.
    quiet: Mutex<Option<Instant>>,
    part: Mutex<Option<Part>>,
    /// Which hostmaster we are connected with, and the number of that connection.
    host: Mutex<Option<(String, u64)>>,
    news: Mutex<Vec<News>>,
    chat: Arc<Mutex<Chat>>,
    /// What the AI is called that sits with us.
    ai: Mutex<Option<String>>,
    voices: Arc<Voices>,
    wake: Arc<Mutex<Option<Wake>>>,
    /// Rises with everything that a connection may have to look at.
    bell: watch::Sender<u64>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Names come from others, so they are only letters, and not too many.
fn tidy(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(LONGEST).collect()
}

fn save(folder: &Path, config: &Mutex<Config>, change: impl FnOnce(&mut Config)) -> Result<()> {
    let mut config = lock(config);
    let mut new = config.clone();
    change(&mut new);
    if new != *config {
        std::fs::create_dir_all(folder).with_context(|| format!("making {}", folder.display()))?;
        podbooth_core::save(&folder.join(FILE), &new)?;
        *config = new;
    }
    Ok(())
}

impl Inner {
    fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    fn change(&self, change: impl FnOnce(&mut Config)) -> Result<()> {
        save(&self.folder, &self.config, change)
    }

    /// As the hostmaster: everyone in the show, by the name of who sits there.
    fn members(&self) -> Vec<Member> {
        let (config, desks) = (self.config(), lock(&self.desks));
        let person = |p: &Peer| desks.get(&p.id).map(|(d, _)| d.person.clone()).filter(|n| !n.trim().is_empty());
        let others = config.peers.iter().map(|p| Member { id: p.id.clone(), name: person(p).unwrap_or_else(|| p.name.clone()) });
        let ai = lock(&self.ai).clone().map(|name| Member { id: AI.to_owned(), name });
        std::iter::once(Member { id: self.me.clone(), name: config.name.clone() }).chain(others).chain(ai).collect()
    }

    fn knows(&self, id: &str) -> bool {
        lock(&self.config).peers.iter().any(|p| p.id == id)
    }

    fn changed(&self) {
        self.bell.send_modify(|n| *n += 1);
        if let Some(wake) = &*lock(&self.wake) {
            wake();
        }
    }

    fn tell(&self, text: String, bad: bool) {
        lock(&self.news).push(News { text, bad });
        self.changed();
    }

    fn link(&self, id: &str, link: Link) {
        lock(&self.links).insert(id.to_owned(), link);
        self.changed();
    }
}

struct Running {
    port: u16,
    inner: Arc<Inner>,
    runtime: Option<tokio::runtime::Runtime>,
    _finder: Option<find::Finder>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            // Waits until the port is free again: whoever starts anew would take us for another program.
            runtime.shutdown_timeout(Duration::from_secs(1));
        }
    }
}

/// Files by recording and name.
pub type Shelf = BTreeMap<(String, String), PathBuf>;

/// PodCasterNet as the window uses it.
pub struct Net {
    folder: PathBuf,
    config: Arc<Mutex<Config>>,
    /// Outlives a change of the settings.
    chat: Arc<Mutex<Chat>>,
    wake: Arc<Mutex<Option<Wake>>>,
    /// Stays inside this computer.
    here: bool,
    running: Option<Running>,
    pub problem: Option<String>,
}

impl Net {
    /// Goes on if it was on last time.
    pub fn new(folder: &Path, here: bool) -> Self {
        let file = folder.join(FILE);
        let (config, problem) = match file.exists().then(|| podbooth_core::load::<Config>(&file)) {
            Some(Ok(config)) => (config, None),
            Some(Err(e)) => (Config::default(), Some(format!("{e:#}"))),
            None => (Config::default(), None),
        };
        let (on, here) = (config.on, here || config.here);
        let config = Arc::new(Mutex::new(config));
        let mut net =
            Self { folder: folder.to_owned(), config, chat: Arc::default(), wake: Arc::default(), here, running: None, problem };
        if on {
            net.restart();
        }
        net
    }

    /// Called from other threads when there is something new to show.
    pub fn on_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        *lock(&self.wake) = Some(Box::new(wake));
    }

    pub fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    pub fn port(&self) -> Option<u16> {
        self.running.as_ref().map(|r| r.port)
    }

    /// Saves, and starts again with what is new.
    pub fn set(&mut self, change: impl FnOnce(&mut Config)) {
        let changed = save(&self.folder, &self.config, |c| {
            change(c);
            c.name = tidy(&c.name);
            if c.name.is_empty() {
                c.name = Config::default().name;
            }
        });
        match changed {
            Ok(()) => self.restart(),
            Err(e) => self.problem = Some(format!("{e:#}")),
        }
    }

    pub fn restart(&mut self) {
        // The old one has to give back its port first.
        (self.running, self.problem) = (None, None);
        if self.config().on {
            match self.start() {
                Ok(running) => self.running = Some(running),
                Err(e) => self.problem = Some(format!("PodCasterNet can't start: {e:#}")),
            }
        }
    }

    fn start(&self) -> Result<Running> {
        std::fs::create_dir_all(&self.folder).with_context(|| format!("making {}", self.folder.display()))?;
        let key = key::Key::load(&self.folder)?;
        let listener = podbooth_web::open(self.config().port, !self.here)?;
        listener.set_nonblocking(true)?;
        let at = listener.local_addr()?;
        let port = at.port();
        let inner = Arc::new(Inner {
            folder: self.folder.clone(),
            me: key.id.clone(),
            config: self.config.clone(),
            found: Mutex::default(),
            links: Mutex::default(),
            desks: Mutex::default(),
            ready: Mutex::default(),
            own: Mutex::default(),
            shelf: Mutex::default(),
            fetch: Mutex::default(),
            clock: Mutex::default(),
            ask: Mutex::default(),
            quiet: Mutex::default(),
            part: Mutex::default(),
            host: Mutex::default(),
            news: Mutex::default(),
            chat: self.chat.clone(),
            ai: Mutex::default(),
            voices: Arc::new(Voices::open(at)?),
            wake: self.wake.clone(),
            bell: watch::Sender::new(0),
        });
        inner.change(|c| c.port = port)?;
        if inner.config().role == Role::Hostmaster {
            // From here on it is ours, also if we were a co-host before.
            let mut chat = lock(&inner.chat);
            if !chat.log.starts_with(&inner.me) {
                chat.log = format!("{} {}", inner.me, talk::nonce()?);
                chat.drafts.clear();
            }
        }
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        {
            let _inside = runtime.enter();
            let listener = tokio::net::TcpListener::from_std(listener)?;
            let talk = talk::Talk::new(inner.clone(), &key);
            match inner.config().role {
                Role::Cohost => drop(runtime.spawn(talk.wait(listener))),
                // Keeps the port open only to tell others that a show has one hostmaster.
                Role::Hostmaster => {
                    runtime.spawn(talk.clone().wait(listener));
                    runtime.spawn(talk.keep());
                }
            }
        }
        // Without it an address can still be typed in.
        let finder = find::Finder::start(&inner, port, self.here);
        if let Err(e) = &finder {
            inner.tell(format!("PodBooth can't look for others in this network: {e:#}"), true);
        }
        Ok(Running { port, inner, runtime: Some(runtime), _finder: finder.ok() })
    }

    fn inner(&self) -> Option<&Arc<Inner>> {
        self.running.as_ref().map(|r| &r.inner)
    }

    /// Forgets what was found, and listens anew.
    pub fn scan(&mut self) {
        if let Some(running) = &mut self.running {
            lock(&running.inner.found).clear();
            running._finder = None;
            match find::Finder::start(&running.inner, running.port, self.here) {
                Ok(finder) => running._finder = Some(finder),
                Err(e) => running.inner.tell(format!("PodBooth can't look for others in this network: {e:#}"), true),
            }
        }
    }

    /// Known ones first, then by name.
    pub fn booths(&self) -> Vec<Booth> {
        let Some(inner) = self.inner() else { return Vec::new() };
        let (peers, found, links) = (self.config().peers, lock(&inner.found), lock(&inner.links));
        let mut all: Vec<Booth> = peers
            .iter()
            .map(|p| Booth {
                id: p.id.clone(),
                name: found.get(&p.id).map_or(&p.name, |f| &f.name).clone(),
                link: match links.get(&p.id) {
                    _ if found.get(&p.id).is_some_and(|f| f.hostmaster) => Link::Hostmaster,
                    Some(link) => link.clone(),
                    None => Link::Connecting,
                },
                paired: true,
                ready: lock(&inner.ready).get(&p.id).filter(|_| links.get(&p.id) == Some(&Link::Connected)).cloned(),
            })
            .collect();
        all.extend(found.iter().filter(|(id, _)| peers.iter().all(|p| p.id != **id)).map(|(id, f)| Booth {
            id: id.clone(),
            name: f.name.clone(),
            link: if f.hostmaster { Link::Hostmaster } else { links.get(id).cloned().unwrap_or(Link::New) },
            paired: false,
            ready: None,
        }));
        all.sort_by_key(|b| (!b.paired, b.name.to_lowercase(), b.id.clone()));
        all
    }

    /// Begins to pair with a booth from the list.
    pub fn connect(&self, id: &str) {
        let addresses = self.addresses(id);
        if !addresses.is_empty() {
            self.pair(addresses, Some(id.to_owned()));
        }
    }

    fn addresses(&self, id: &str) -> Vec<SocketAddr> {
        let Some(inner) = self.inner() else { return Vec::new() };
        let found = lock(&inner.found).get(id).map(|f| f.addresses.clone()).unwrap_or_default();
        self.config().peers.into_iter().find(|p| p.id == id).and_then(|p| p.address).into_iter().chain(found).collect()
    }

    /// Begins to pair with whoever answers there, such as `192.168.1.20:8001`.
    pub fn connect_to(&self, address: &str) -> Result<()> {
        let address =
            address.trim().parse().context("An address looks like 192.168.1.20:8001. The other PodBooth shows its own")?;
        self.pair(vec![address], None);
        Ok(())
    }

    fn pair(&self, addresses: Vec<SocketAddr>, id: Option<String>) {
        if let Some(running) = &self.running
            && let Some(runtime) = &running.runtime
            && let Ok(key) = key::Key::load(&self.folder)
        {
            runtime.spawn(talk::Talk::new(running.inner.clone(), &key).pair(addresses, id));
        }
    }

    pub fn pairing(&self) -> Option<Pairing> {
        lock(&self.inner()?.ask).as_ref().map(|a| a.pairing.clone())
    }

    /// Whether both screens show the same number.
    pub fn answer(&self, same: bool) {
        let Some(inner) = self.inner() else { return };
        if let Some(ask) = &mut *lock(&inner.ask) {
            (ask.answer, ask.pairing.answered) = (Some(same), true);
        }
        inner.changed();
    }

    pub fn forget(&self, id: &str) {
        let Some(inner) = self.inner() else { return };
        if let Err(e) = inner.change(|c| c.peers.retain(|p| p.id != id)) {
            inner.tell(format!("{e:#}"), true);
        }
        lock(&inner.links).remove(id);
        inner.changed();
    }

    /// Who reads what, for all booths with a person. The connections send only what is new.
    pub fn share(&self, desks: Vec<(String, Desk, Roll)>) {
        let Some(inner) = self.inner() else { return };
        let mut now = lock(&inner.desks);
        let mut new: BTreeMap<_, _> = desks.into_iter().map(|(id, desk, roll)| (id, (desk, roll))).collect();
        for (id, (_, roll)) in &mut new {
            if let Some((_, old)) = now.get(id).filter(|(_, old)| old.agrees(roll)) {
                *roll = *old;
            }
        }
        if *now != new {
            *now = new;
            drop(now);
            // Without waking the window, which is where this comes from.
            inner.bell.send_modify(|n| *n += 1);
        }
    }

    /// As a co-host: what the hostmaster may fetch, and where it is.
    pub fn offer(&self, shelf: Shelf) {
        if let Some(inner) = self.inner() {
            *lock(&inner.shelf) = shelf;
        }
    }

    /// As the hostmaster: fetches a file, going on where it ended last time. One at a time; [`Net::fetched`] tells how far it is.
    pub fn fetch(&self, booth: &str, offer: &Offer, to: PathBuf) {
        let Some(running) = &self.running else { return };
        let (Some(runtime), Ok(key)) = (&running.runtime, key::Key::load(&self.folder)) else { return };
        let number = {
            let mut fetch = lock(&running.inner.fetch);
            *fetch = Fetch { number: fetch.number + 1, size: offer.size, ..Fetch::default() };
            fetch.number
        };
        let addresses = self.addresses(booth);
        runtime.spawn(talk::Talk::new(running.inner.clone(), &key).fetch(addresses, booth.to_owned(), offer.clone(), to, number));
    }

    pub fn fetched(&self) -> Option<Fetch> {
        self.inner().map(|i| lock(&i.fetch).clone())
    }

    /// As a co-host: how we are doing. Sent when it changes.
    pub fn ready(&self, ready: Ready) {
        let Some(inner) = self.inner() else { return };
        let mut own = lock(&inner.own);
        if *own != ready {
            *own = ready;
            drop(own);
            inner.bell.send_modify(|n| *n += 1);
        }
    }

    /// Whether the hostmaster may start our recording. Without starting the network again.
    pub fn allow(&mut self, allowed: bool) {
        if let Err(e) = save(&self.folder, &self.config, |c| c.allowed = allowed) {
            self.problem = Some(format!("{e:#}"));
        }
    }

    /// Whether we talk with the others. Without starting the network again.
    pub fn set_voice(&mut self, on: bool) {
        if let Err(e) = save(&self.folder, &self.config, |c| c.voice = on) {
            self.problem = Some(format!("{e:#}"));
        }
        if let Some(inner) = self.inner() {
            inner.changed();
        }
    }

    /// The way to everyone whose voice is on. Another one after the network was started again.
    pub fn voices(&self) -> Option<Arc<Voices>> {
        self.inner().map(|i| i.voices.clone())
    }

    /// A moment on the clock of the hostmaster, which is ours if that's us.
    pub fn show_time(&self, at: Instant) -> Option<f64> {
        let ours = clock::seconds(at);
        match self.config().role {
            Role::Hostmaster => Some(ours),
            Role::Cohost => lock(&self.inner()?.clock).theirs(ours),
        }
    }

    /// For a new recording of everyone.
    pub fn name_recording() -> Option<String> {
        talk::nonce().ok().map(|n| n.chars().take(16).collect())
    }

    /// What we were given, as a co-host.
    pub fn part(&self) -> Option<Part> {
        lock(&self.inner()?.part).clone()
    }

    /// The key of the hostmaster who is connected at the moment.
    pub fn host(&self) -> Option<String> {
        lock(&self.inner()?.host).as_ref().map(|h| h.0.clone())
    }

    /// Which hostmaster is connected at the moment.
    pub fn hostmaster(&self) -> Option<String> {
        let id = lock(&self.inner()?.host).as_ref()?.0.clone();
        self.config().peers.into_iter().find(|p| p.id == id).map(|p| p.name)
    }

    /// Messages, what still waits for the connection, and our own key.
    pub fn chat(&self) -> (Vec<Message>, Vec<Draft>, String) {
        let Some(inner) = self.inner() else { return Default::default() };
        let chat = lock(&inner.chat);
        let mine = chat.messages.iter().filter(|m| m.is_for(&inner.me)).cloned().collect();
        (mine, chat.drafts.clone(), inner.me.clone())
    }

    /// Everyone in the show but us.
    pub fn people(&self) -> Vec<Member> {
        let Some(inner) = self.inner() else { return Vec::new() };
        let all = if self.config().role == Role::Hostmaster { inner.members() } else { lock(&inner.chat).people.clone() };
        all.into_iter().filter(|m| m.id != inner.me).collect()
    }

    /// To everyone, or only to one.
    /// As the hostmaster: an AI of this name is in the show, or none.
    pub fn seat_ai(&self, name: Option<String>) {
        let Some(inner) = self.inner() else { return };
        let name = name.map(|n| tidy(&n));
        let mut now = lock(&inner.ai);
        if *now != name {
            *now = name;
            drop(now);
            inner.bell.send_modify(|n| *n += 1);
        }
    }

    /// What the AI may read: what everyone reads, and what is only for it.
    pub fn chat_for_ai(&self) -> Vec<Message> {
        let Some(inner) = self.inner() else { return Vec::new() };
        lock(&inner.chat).after(0, AI)
    }

    pub fn say_as_ai(&self, to: Option<String>, text: &str) {
        let Some(inner) = self.inner() else { return };
        let (Some(name), Ok(key)) = (lock(&inner.ai).clone(), talk::nonce()) else { return };
        lock(&inner.chat).add(&key, AI, &name, to, text);
        inner.changed();
    }

    pub fn say(&self, to: Option<String>, text: &str) {
        let Some(inner) = self.inner() else { return };
        let Ok(key) = talk::nonce() else { return };
        let config = self.config();
        {
            let mut chat = lock(&inner.chat);
            match config.role {
                Role::Hostmaster => chat.add(&key, &inner.me, &config.name, to, text),
                Role::Cohost => chat.write(Draft { key, to, text: chat::tidy(text) }),
            }
        }
        inner.changed();
    }

    pub fn leave(&self) {
        if let Some(inner) = self.inner() {
            *lock(&inner.part) = None;
            inner.changed();
        }
    }

    pub fn news(&self) -> Vec<News> {
        self.inner().map(|i| std::mem::take(&mut *lock(&i.news))).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// As with a VPN, Docker, or cable and Wi-Fi at once.
    #[test]
    fn the_right_one_of_many_addresses_is_found() {
        let at = std::env::temp_dir().join(format!("podbooth-addresses-{}", std::process::id()));
        let open = |name: &str, role| {
            let mut net = Net::new(&at.join(name), true);
            net.set(|c| (c.on, c.name, c.role) = (true, name.to_owned(), role));
            assert_eq!(net.problem, None);
            net
        };
        let (host, alex, lee) = (open("host", Role::Hostmaster), open("alex", Role::Cohost), open("lee", Role::Cohost));
        // Takes calls and never says a word.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let here = |port: u16| SocketAddr::from(([127, 0, 0, 1], port));
        let me = alex.inner().unwrap().me.clone();
        let addresses = vec![here(1), silent.local_addr().unwrap(), here(lee.port().unwrap())];
        let begun = Instant::now();
        lock(&host.inner().unwrap().found).clear();
        host.pair(addresses, Some(me.clone()));
        // The right one is told only later.
        std::thread::sleep(std::time::Duration::from_millis(900));
        let addresses = vec![here(alex.port().unwrap())];
        let found = Found { full: String::new(), name: "alex".into(), hostmaster: false, addresses };
        lock(&host.inner().unwrap().found).insert(me, found);
        let code = loop {
            assert!(
                begun.elapsed().as_secs() < 4,
                "{}",
                host.news().iter().map(|n| n.text.as_str()).collect::<Vec<_>>().join(", ")
            );
            if let (Some(ours), Some(theirs)) = (host.pairing(), alex.pairing()) {
                break (ours.code, theirs.code);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(code.0, code.1);
        assert!(lee.pairing().is_none());
        drop((host, alex, lee));
        std::fs::remove_dir_all(at).unwrap();
    }
}
