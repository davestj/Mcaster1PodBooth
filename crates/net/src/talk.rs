// SPDX-License-Identifier: GPL-3.0-or-later
//! The connections: getting to know each other, and then the show.

use std::collections::BTreeSet;
use std::io::SeekFrom;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;
use tokio_rustls::{TlsAcceptor, TlsConnector};

use crate::clock;
use crate::key::{Key, hex, id};
use crate::voice::Keys;
use crate::wire::{Line, PROTOCOL, Word};
use crate::{Ask, Inner, Link, News, Offer, Pairing, Part, Peer, Role, Roll, lock, tidy};

const PATIENCE: Duration = Duration::from_secs(5);
/// How long two people may take to look at each other's screen.
const LOOKING: Duration = Duration::from_secs(120);
/// Says that it is still there, and how long without that means it isn't.
const PULSE: Duration = Duration::from_secs(2);
const SILENCE: Duration = Duration::from_secs(7);
/// Between the first tries at the addresses of one booth.
const STAGGER: Duration = Duration::from_millis(200);
const NOBODY: &str = "It can't be reached. Is PodBooth open there, with PodCasterNet on?";
const STRANGE: &str = "Something answers there, but not as a PodBooth. A firewall may hold PodBooth back on that computer: on a Mac, allow it in \
                       System Settings, Network, Firewall, Options.";
const AGAIN: Duration = Duration::from_secs(2);
/// After pairing failed nobody can ask for so long.
const QUIET: Duration = Duration::from_secs(10);
const MOST: usize = 16;
/// Bytes of a recording that go out at once.
const PIECE: usize = 256 << 10;

static NUMBER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct Talk {
    inner: Arc<Inner>,
    accept: TlsAcceptor,
    connect: TlsConnector,
}

/// Somebody who has proven which key they have.
struct Other {
    id: String,
    name: String,
    line: Line,
}

/// Takes the question back when the connection ends, however it ends.
struct Asking<'a>(&'a Inner);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        *lock(&self.0.ask) = None;
        self.0.changed();
    }
}

/// What both sides compute from both keys and both secrets. Somebody in between has other keys, so other numbers.
fn code(hostmaster: &str, cohost: &str, theirs: [&str; 2]) -> String {
    let all = digest(&SHA256, format!("podcasternet 1 {hostmaster} {cohost} {} {}", theirs[0], theirs[1]).as_bytes());
    let number = all.as_ref().iter().take(8).fold(0u64, |n, b| n << 8 | u64::from(*b)) % 1_000_000;
    format!("{:03} {:03}", number / 1000, number % 1000)
}

pub fn nonce() -> Result<String> {
    let mut bytes = [0; 32];
    SystemRandom::new().fill(&mut bytes).ok().context("no random numbers")?;
    Ok(hex(&bytes))
}

impl Talk {
    pub fn new(inner: Arc<Inner>, key: &Key) -> Self {
        Self { inner, accept: key.server.clone().into(), connect: key.client.clone().into() }
    }

    fn hello(&self, them: &str, pair: bool, carry: bool) -> Word {
        let config = self.inner.config();
        Word::Hello { protocol: PROTOCOL, name: config.name, role: config.role, known: self.inner.knows(them), pair, carry }
    }

    // As a co-host: waits for the hostmaster.

    pub async fn wait(self, listener: TcpListener) {
        let places = Arc::new(Semaphore::new(MOST));
        while let Ok(place) = places.clone().acquire_owned().await {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            };
            let talk = self.clone();
            tokio::spawn(async move {
                let _place = place;
                // Why somebody didn't get in is told to them, not to us.
                let _ = talk.welcome(stream).await;
            });
        }
    }

    async fn welcome(&self, stream: TcpStream) -> Result<()> {
        let _ = stream.set_nodelay(true);
        let tls = timeout(PATIENCE, self.accept.accept(stream)).await??;
        let them = tls.get_ref().1.peer_certificates().and_then(|c| c.first()).map(id).context("no key")?;
        let mut line = Line::new(tls);
        line.say(&self.hello(&them, false, false)).await?;
        let Word::Hello { protocol, name, role, known, pair, carry } = line.hear(PATIENCE).await? else { bail!("no greeting") };
        let (inner, name) = (&self.inner, tidy(&name));
        if protocol != PROTOCOL || role != Role::Hostmaster || inner.config().role != Role::Cohost {
            // They see the same from our greeting, and say it to their person.
            line.part().await;
            return Ok(());
        }
        let mut other = Other { id: them, name, line };
        if carry {
            // Only for the hostmaster whose show this is.
            let ours = known && inner.knows(&other.id) && lock(&inner.host).as_ref().is_some_and(|(host, _)| *host == other.id);
            return if ours { self.hand_out(other).await } else { Ok(()) };
        }
        let elsewhere = lock(&inner.host).as_ref().is_some_and(|(host, _)| *host != other.id);
        if elsewhere {
            other.line.refuse("It is in another show at the moment.").await;
            return Ok(());
        }
        if !(known && inner.knows(&other.id)) {
            if !pair {
                other.line.refuse("It doesn't know this PodBooth any more. Pair them again.").await;
                return Ok(());
            }
            let busy = lock(&inner.quiet).is_some_and(|q| q.elapsed() < QUIET) || lock(&inner.ask).is_some();
            if busy {
                other.line.refuse("It can't be asked right now. Try again in a moment.").await;
                return Ok(());
            }
            let mine = nonce()?;
            let Word::Commit { hash } = other.line.hear(PATIENCE).await? else { bail!("no commitment") };
            other.line.say(&Word::Nonce { nonce: mine.clone() }).await?;
            let Word::Nonce { nonce: theirs } = other.line.hear(PATIENCE).await? else { bail!("no secret") };
            ensure!(hex(digest(&SHA256, theirs.as_bytes()).as_ref()) == hash, "the secret was changed");
            let code = code(&other.id, &inner.me, [&theirs, &mine]);
            if let Err(e) = self.compare(&mut other, code).await {
                // However it ended, so that nobody can fill our screen with questions.
                *lock(&inner.quiet) = Some(Instant::now());
                return Err(e);
            }
        }
        self.remember(&other, None)?;
        self.take_part(other).await
    }

    /// Gives recordings to the hostmaster, as long as they ask.
    async fn hand_out(&self, mut other: Other) -> Result<()> {
        other.line.befriend();
        while let Word::Want { recording, file, from } = other.line.hear(SILENCE).await? {
            let path = lock(&self.inner.shelf).get(&(recording, file)).cloned();
            let Some(mut file) = (match path {
                Some(path) => tokio::fs::File::open(path).await.ok(),
                None => None,
            }) else {
                other.line.refuse("This recording is not there any more.").await;
                return Ok(());
            };
            other.line.say(&Word::Sending { size: file.metadata().await?.len() }).await?;
            file.seek(SeekFrom::Start(from)).await?;
            loop {
                let mut piece = Vec::with_capacity(PIECE);
                if (&mut file).take(PIECE as u64).read_to_end(&mut piece).await? == 0 {
                    break;
                }
                other.line.say(&Word::Data(piece)).await?;
            }
        }
        Ok(())
    }

    /// Takes what the hostmaster sends, until the connection ends.
    async fn take_part(&self, mut other: Other) -> Result<()> {
        let inner = &self.inner;
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        {
            let mut host = lock(&inner.host);
            // Two at the same moment. The same one again replaces its old connection, which may be dead.
            if host.as_ref().is_some_and(|(h, _)| *h != other.id) {
                return Ok(());
            }
            *host = Some((other.id.clone(), number));
        }
        inner.changed();
        other.line.befriend();
        let mut lane = None;
        let result = self.listen(&mut other, number, &mut lane).await;
        if let Some(session) = lane {
            inner.voices.remove(&other.id, session);
        }
        let mut host = lock(&inner.host);
        if host.as_ref().is_some_and(|(_, n)| *n == number) {
            *host = None;
            // The script goes on by itself.
            if let Some(part) = &mut *lock(&inner.part) {
                part.lost = true;
            }
        }
        drop(host);
        inner.changed();
        result
    }

    /// `lane` is that of our voice, as long as it is on.
    async fn listen(&self, other: &mut Other, number: u64, lane: &mut Option<u32>) -> Result<()> {
        let inner = &self.inner;
        let mut bell = inner.bell.subscribe();
        let mut pulse = tokio::time::interval(PULSE);
        let mut heard = Instant::now();
        // What we wrote goes out once in each connection, until the log has it.
        let mut wrote = BTreeSet::new();
        // Another hostmaster, or the same one started again, has another clock.
        *lock(&inner.clock) = clock::Clock::default();
        let mut told = None;
        loop {
            let mut own = lock(&inner.own).clone();
            own.voice = inner.config().voice;
            if let Some(session) = lane.take_if(|_| !own.voice) {
                inner.voices.remove(&other.id, session);
                inner.changed();
            }
            if told.as_ref() != Some(&own) {
                other.line.say(&Word::Ready(own.clone())).await?;
                told = Some(own);
            }
            let drafts = lock(&inner.chat).drafts.clone();
            for draft in drafts {
                if wrote.insert(draft.key.clone()) {
                    other.line.say(&Word::Say { key: draft.key, to: draft.to, text: draft.text }).await?;
                }
            }
            tokio::select! {
                word = other.line.words.recv() => {
                    heard = Instant::now();
                    match word.context("closed")? {
                        Word::Log { log } => {
                            let number = {
                                let mut chat = lock(&inner.chat);
                                chat.follow(log.clone());
                                chat.last
                            };
                            other.line.say(&Word::Seen { log, number }).await?;
                        }
                        Word::Time { at, here } => {
                            lock(&inner.clock).answer(at, here, clock::seconds(Instant::now()));
                            continue;
                        }
                        Word::Chat(message) => lock(&inner.chat).take(message, &inner.me),
                        Word::Nobody { key } => {
                            lock(&inner.chat).drafts.retain(|d| d.key != key);
                            inner.tell("Your last private message was not sent: they are not in the show any more.".into(), true);
                        }
                        Word::People { mut people } => {
                            people.truncate(100);
                            people.iter_mut().for_each(|p| p.name = tidy(&p.name));
                            lock(&inner.chat).people = people;
                        }
                        Word::Desk(desk) => {
                            let mut part = lock(&inner.part);
                            let roll = part.as_ref().map_or_else(|| Roll::new(0.0, false), |p| p.roll);
                            *part = Some(Part { hostmaster: other.name.clone(), lost: false, desk, roll });
                        }
                        Word::Roll { at, run } => {
                            if let Some(part) = &mut *lock(&inner.part) {
                                part.roll = Roll::new(at, run);
                            }
                        }
                        Word::Free => *lock(&inner.part) = None,
                        Word::Voice { session, ours, yours } => {
                            // We may have turned it off meanwhile.
                            if inner.config().voice {
                                inner.voices.add(&other.id, &Keys { session, ours: yours, theirs: ours })?;
                                *lane = Some(session);
                                other.line.say(&Word::VoiceAt { port: inner.voices.port()? }).await?;
                            }
                        }
                        Word::VoiceEnd => {
                            if let Some(session) = lane.take() {
                                inner.voices.remove(&other.id, session);
                            }
                        }
                        Word::No { .. } => {
                            *lock(&inner.part) = None;
                            return Ok(());
                        }
                        _ => continue,
                    }
                    inner.changed();
                }
                _ = pulse.tick() => {
                    other.line.say(&Word::Alive).await?;
                    other.line.say(&Word::Ask { at: clock::seconds(Instant::now()) }).await?;
                    ensure!(heard.elapsed() < SILENCE, "nothing was heard");
                }
                _ = bell.changed() => {}
            }
            if lock(&inner.host).as_ref().is_none_or(|(_, n)| *n != number) {
                return Ok(());
            }
            if !inner.knows(&other.id) {
                *lock(&inner.part) = None;
                other.line.refuse("It doesn't know this PodBooth any more. Pair them again.").await;
                return Ok(());
            }
        }
    }

    // As the hostmaster: goes to the others.

    /// Keeps up the connections with all booths that we know.
    pub async fn keep(self) {
        let busy: Arc<Mutex<BTreeSet<String>>> = Arc::default();
        loop {
            for peer in self.inner.config().peers {
                let found = lock(&self.inner.found).get(&peer.id).map(|f| f.addresses.clone()).unwrap_or_default();
                let addresses: Vec<SocketAddr> = peer.address.into_iter().chain(found).collect();
                if addresses.is_empty() || !lock(&busy).insert(peer.id.clone()) {
                    continue;
                }
                let (talk, busy) = (self.clone(), busy.clone());
                tokio::spawn(async move {
                    // Pairing may have connected it meanwhile.
                    if lock(&talk.inner.links).get(&peer.id) != Some(&Link::Connected) {
                        let _ = talk.go(addresses, Some(peer.id.clone()), false).await;
                    }
                    tokio::time::sleep(AGAIN).await;
                    lock(&busy).remove(&peer.id);
                });
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// A recording from a booth, over a connection of its own so that cues and chat don't wait for it.
    pub async fn fetch(self, addresses: Vec<SocketAddr>, who: String, offer: Offer, to: PathBuf, number: u64) {
        let result = self.bring(addresses, &who, &offer, &to, number).await.map_err(|e| format!("{e:#}"));
        {
            let mut fetch = lock(&self.inner.fetch);
            if fetch.number == number {
                fetch.result = Some(result);
            }
        }
        self.inner.changed();
    }

    async fn bring(&self, addresses: Vec<SocketAddr>, who: &str, offer: &Offer, to: &Path, number: u64) -> Result<()> {
        let (mut other, _) = self.meet(addresses, Some(who), false, true).await?;
        other.line.befriend();
        let mut file = tokio::fs::File::options().create(true).append(true).open(to).await?;
        let mut done = file.metadata().await?.len();
        if done > offer.size {
            file.set_len(0).await?;
            done = 0;
        }
        let (recording, name) = (offer.recording.clone(), offer.file.clone());
        other.line.say(&Word::Want { recording, file: name, from: done }).await?;
        match other.line.hear(SILENCE).await? {
            Word::Sending { size } => ensure!(size == offer.size, "the recording changed there"),
            Word::No { why } => bail!(tidy_reason(&why)),
            _ => bail!("it has no recordings"),
        }
        let mut shown = Instant::now();
        while done < offer.size {
            let Word::Data(piece) = other.line.hear(SILENCE).await? else { bail!("the recording broke off") };
            done += piece.len() as u64;
            ensure!(!piece.is_empty() && done <= offer.size, "the recording is not as long as it should be");
            file.write_all(&piece).await?;
            {
                let mut fetch = lock(&self.inner.fetch);
                ensure!(fetch.number == number, "another recording is fetched now");
                fetch.done = done;
            }
            if shown.elapsed() > Duration::from_millis(200) {
                shown = Instant::now();
                self.inner.changed();
            }
        }
        file.sync_all().await?;
        Ok(())
    }

    /// Because a person asked for it, so they hear when it doesn't work.
    pub async fn pair(self, addresses: Vec<SocketAddr>, who: Option<String>) {
        if let Err(e) = self.go(addresses, who, true).await {
            self.inner.tell(format!("{e:#}"), true);
        }
    }

    async fn go(&self, addresses: Vec<SocketAddr>, who: Option<String>, pair: bool) -> Result<()> {
        let inner = &self.inner;
        let met = self.meet(addresses, who.as_deref(), pair, false).await;
        let (other, address) = match met {
            Ok(met) => met,
            Err(e) => {
                if let Some(who) = &who {
                    if inner.knows(who) {
                        inner.link(who, Link::Away(format!("{e:#}")));
                    } else {
                        lock(&inner.links).remove(who);
                    }
                }
                return Err(e);
            }
        };
        self.remember(&other, Some(address))?;
        let (id, name) = (other.id.clone(), other.name.clone());
        if matches!(lock(&inner.links).get(&id), Some(Link::Away(_))) {
            // Takes the place of the message that it was gone.
            lock(&inner.news).push(News { text: format!("{name} is connected."), bad: false });
        }
        inner.link(&id, Link::Connected);
        let mut lane = None;
        let why = self.lead(other, address, &mut lane).await;
        if let Some(session) = lane {
            inner.voices.remove(&id, session);
        }
        let why = match why {
            Ok(why) => why,
            Err(_) => "Connection lost. Trying again.".to_owned(),
        };
        if inner.knows(&id) {
            inner.link(&id, Link::Away(why));
            inner.tell(format!("{name} is not connected any more. PodBooth keeps trying."), true);
        }
        Ok(())
    }

    /// A computer has an address in each of its networks, and behind some of them may be nobody, or somebody else. So we try all,
    /// one shortly after the other, and take the first that proves to be the booth we look for. The network tells us the addresses
    /// one by one, so some may come only while we try.
    async fn reach(&self, addresses: Vec<SocketAddr>, who: Option<&str>) -> Result<(TlsStream<TcpStream>, String, SocketAddr)> {
        let mut tries = JoinSet::new();
        let mut seen = BTreeSet::new();
        let mut next = tokio::time::interval(STAGGER);
        let mut why = None;
        loop {
            tokio::select! {
                _ = next.tick() => {
                    let found = who.and_then(|w| lock(&self.inner.found).get(w).map(|f| f.addresses.clone())).unwrap_or_default();
                    match addresses.iter().copied().chain(found).find(|a| !seen.contains(a)) {
                        Some(address) => {
                            seen.insert(address);
                            let (talk, who) = (self.clone(), who.map(str::to_owned));
                            tries.spawn(async move { talk.greet(address, who.as_deref()).await });
                        }
                        None if tries.is_empty() => return Err(why.unwrap_or_else(|| anyhow!(NOBODY))),
                        None => {}
                    }
                }
                Some(tried) = tries.join_next() => match tried {
                    Ok(Ok(met)) => return Ok(met),
                    // That somebody answered says more than that nobody did.
                    Ok(Err((answered, e))) if answered || why.is_none() => why = Some(e),
                    _ => {}
                }
            }
        }
    }

    /// Who is there? An error tells whether anyone answered.
    async fn greet(
        &self,
        address: SocketAddr,
        who: Option<&str>,
    ) -> Result<(TlsStream<TcpStream>, String, SocketAddr), (bool, anyhow::Error)> {
        let strange = || (true, anyhow!(STRANGE));
        let stream = timeout(PATIENCE, TcpStream::connect(address)).await.ok().and_then(Result::ok);
        let stream = stream.ok_or_else(|| (false, anyhow!(NOBODY)))?;
        let _ = stream.set_nodelay(true);
        let name = ServerName::try_from("podbooth").map_err(|e| (false, e.into()))?;
        let tls = timeout(PATIENCE, self.connect.connect(name, stream)).await.ok().and_then(Result::ok).ok_or_else(strange)?;
        let them = tls.get_ref().1.peer_certificates().and_then(|c| c.first()).map(id).ok_or_else(strange)?;
        if them == self.inner.me {
            return Err((true, anyhow!("That is this PodBooth itself.")));
        }
        if who.is_some_and(|w| w != them) {
            return Err((true, anyhow!("Another PodBooth is at this address now.")));
        }
        Ok((tls, them, address))
    }

    /// Connects, and pairs if both don't know each other yet.
    async fn meet(&self, addresses: Vec<SocketAddr>, who: Option<&str>, pair: bool, carry: bool) -> Result<(Other, SocketAddr)> {
        let inner = &self.inner;
        let (tls, them, address) = self.reach(addresses, who).await?;
        let mut line = Line::new(tls);
        line.say(&self.hello(&them, pair, carry)).await?;
        let Word::Hello { protocol, name, role, known, .. } = line.hear(PATIENCE).await? else { bail!(STRANGE) };
        let name = tidy(&name);
        ensure!(protocol == PROTOCOL, "{name} runs another version of PodBooth. Update both.");
        ensure!(role == Role::Cohost, "{name} is a hostmaster too, and a show has only one. Make it a co-host there.");
        let mut other = Other { id: them, name, line };
        if !(known && inner.knows(&other.id)) {
            ensure!(pair, "It doesn't know this PodBooth any more. Pair them again.");
            ensure!(lock(&inner.ask).is_none(), "Finish pairing the other booth first.");
            let mine = nonce()?;
            other.line.say(&Word::Commit { hash: hex(digest(&SHA256, mine.as_bytes()).as_ref()) }).await?;
            let theirs = match other.line.hear(PATIENCE).await? {
                Word::Nonce { nonce } => nonce,
                Word::No { why } => bail!("{}: {}", other.name, tidy_reason(&why)),
                _ => bail!(STRANGE),
            };
            other.line.say(&Word::Nonce { nonce: mine.clone() }).await?;
            let code = code(&inner.me, &other.id, [&mine, &theirs]);
            self.compare(&mut other, code).await?;
        }
        Ok((other, address))
    }

    /// Sends what is new, until the connection ends. Says why it did.
    async fn lead(&self, mut other: Other, address: SocketAddr, lane: &mut Option<u32>) -> Result<String> {
        let inner = &self.inner;
        other.line.befriend();
        let mut bell = inner.bell.subscribe();
        let mut pulse = tokio::time::interval(PULSE);
        let mut heard = Instant::now();
        let (mut desk, mut roll, mut free) = (None, None, false);
        let log = lock(&inner.chat).log.clone();
        other.line.say(&Word::Log { log: log.clone() }).await?;
        // What they said in an earlier connection.
        lock(&inner.ready).remove(&other.id);
        // Nothing until they said what they have seen.
        let (mut seen, mut people) = (None, Vec::new());
        loop {
            let now = inner.members();
            if now != people {
                other.line.say(&Word::People { people: now.clone() }).await?;
                people = now;
            }
            if let Some(number) = &mut seen {
                let new = lock(&inner.chat).after(*number, &other.id);
                for message in new {
                    *number = message.number;
                    other.line.say(&Word::Chat(message)).await?;
                }
            }
            let voice = inner.config().voice && lock(&inner.ready).get(&other.id).is_some_and(|r| r.voice);
            if voice && lane.is_none() {
                let keys = Keys::new()?;
                inner.voices.add(&other.id, &keys)?;
                *lane = Some(keys.session);
                other.line.say(&Word::Voice { session: keys.session, ours: keys.ours, yours: keys.theirs }).await?;
                inner.changed();
            } else if let Some(session) = lane.take_if(|_| !voice) {
                inner.voices.remove(&other.id, session);
                other.line.say(&Word::VoiceEnd).await?;
                inner.changed();
            }
            let want = lock(&inner.desks).get(&other.id).cloned();
            match want {
                Some((new, clock)) => {
                    free = false;
                    if desk.as_ref() != Some(&new) {
                        other.line.say(&Word::Desk(new.clone())).await?;
                        desk = Some(new);
                    }
                    if roll != Some(clock) {
                        other.line.say(&Word::Roll { at: clock.now(), run: clock.run }).await?;
                        roll = Some(clock);
                    }
                }
                None if !free => {
                    other.line.say(&Word::Free).await?;
                    (desk, roll, free) = (None, None, true);
                }
                None => {}
            }
            tokio::select! {
                word = other.line.words.recv() => {
                    heard = Instant::now();
                    match word.context("closed")? {
                        Word::No { why } => return Ok(tidy_reason(&why)),
                        Word::Ask { at } => other.line.say(&Word::Time { at, here: clock::seconds(Instant::now()) }).await?,
                        // To the address where we reached them, so that they can't send it elsewhere.
                        Word::VoiceAt { port } => inner.voices.aim(&other.id, address.ip(), port),
                        Word::Ready(mut ready) => {
                            ready.tidy();
                            lock(&inner.ready).insert(other.id.clone(), ready);
                            inner.changed();
                        }
                        Word::Seen { log: theirs, number } => seen = Some(if theirs == log { number } else { 0 }),
                        Word::Say { key, to, text } => {
                            // The name is the one we gave them, and it can only go to somebody in the show.
                            let name = people.iter().find(|m| m.id == other.id).map_or(&other.name, |m| &m.name);
                            if to.as_ref().is_none_or(|to| people.iter().any(|m| m.id == *to)) {
                                lock(&inner.chat).add(&key, &other.id, name, to, &text);
                                inner.changed();
                            } else {
                                other.line.say(&Word::Nobody { key }).await?;
                            }
                        }
                        _ => {}
                    }
                }
                _ = pulse.tick() => {
                    other.line.say(&Word::Alive).await?;
                    ensure!(heard.elapsed() < SILENCE, "nothing was heard");
                }
                _ = bell.changed() => {}
            }
            if !inner.knows(&other.id) {
                other.line.refuse("The hostmaster removed this PodBooth.").await;
                return Ok(String::new());
            }
        }
    }

    // Both.

    /// Shows the number, and goes on only when both people say that it is the same.
    async fn compare(&self, other: &mut Other, code: String) -> Result<()> {
        let inner = &self.inner;
        {
            let mut ask = lock(&inner.ask);
            ensure!(ask.is_none(), "Finish pairing the other booth first.");
            let pairing = Pairing { name: other.name.clone(), code, answered: false };
            *ask = Some(Ask { pairing, answer: None });
        }
        let _asking = Asking(inner);
        let mut bell = inner.bell.subscribe();
        inner.changed();
        let until = tokio::time::Instant::now() + LOOKING;
        let (mut we, mut they) = (false, false);
        while !(we && they) {
            tokio::select! {
                word = other.line.words.recv() => match word {
                    Some(Word::Yes) => they = true,
                    Some(Word::No { .. }) | None => bail!("{} was not paired: the other side ended it.", other.name),
                    Some(_) => {}
                },
                _ = bell.changed() => {
                    let answer = lock(&inner.ask).as_ref().and_then(|a| a.answer);
                    match answer {
                        Some(true) if !we => {
                            other.line.say(&Word::Yes).await?;
                            we = true;
                        }
                        Some(false) => {
                            other.line.refuse("").await;
                            bail!("{} was not paired.", other.name);
                        }
                        _ => {}
                    }
                }
                () = tokio::time::sleep_until(until) => {
                    other.line.refuse("").await;
                    bail!("{} was not paired: nobody answered in time.", other.name);
                }
            }
        }
        inner.tell(format!("{} and this PodBooth know each other now.", other.name), false);
        Ok(())
    }

    fn remember(&self, other: &Other, address: Option<SocketAddr>) -> Result<()> {
        self.inner.change(|c| {
            let old = c.peers.iter_mut().find(|p| p.id == other.id);
            match old {
                Some(peer) => {
                    peer.name.clone_from(&other.name);
                    peer.address = address.or(peer.address);
                }
                None => c.peers.push(Peer { id: other.id.clone(), name: other.name.clone(), address }),
            }
        })
    }
}

/// What the other side says may be anything.
fn tidy_reason(why: &str) -> String {
    let why: String = why.chars().filter(|c| !c.is_control()).take(160).collect();
    if why.is_empty() { "It ended the connection.".to_owned() } else { why }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_depends_on_everything() {
        let first = code("a", "b", ["1", "2"]);
        assert_eq!((first.len(), first.as_bytes()[3]), (7, b' '));
        for other in
            [code("x", "b", ["1", "2"]), code("a", "x", ["1", "2"]), code("a", "b", ["x", "2"]), code("a", "b", ["1", "x"])]
        {
            assert_ne!(first, other);
        }
    }
}
