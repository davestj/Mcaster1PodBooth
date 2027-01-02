// SPDX-License-Identifier: GPL-3.0-or-later
//! The way that voices take: small packets that may get lost, because one that comes too late is of no use. The keys come over the
//! connection that is there already, new ones for each time.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Mutex;

use anyhow::{Context, Result};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};

use crate::lock;

/// Which lane it is, and the number of the packet.
const HEAD: usize = 12;
const KEY: usize = 32;
const LONGEST: usize = 1400;
/// Packets that are looked at in one go, so that a flood can't hold us up.
const MOST: usize = 400;

/// For one connection: two secrets, one for each direction.
#[derive(Debug, Clone, PartialEq)]
pub struct Keys {
    pub session: u32,
    pub ours: String,
    pub theirs: String,
}

impl Keys {
    pub fn new() -> Result<Self> {
        let mut bytes = [0; 4];
        SystemRandom::new().fill(&mut bytes).ok().context("no random numbers")?;
        Ok(Self { session: u32::from_be_bytes(bytes), ours: crate::talk::nonce()?, theirs: crate::talk::nonce()? })
    }
}

fn key(text: &str) -> Result<LessSafeKey> {
    let byte = |i: usize| text.get(i * 2..i * 2 + 2).and_then(|t| u8::from_str_radix(t, 16).ok());
    let bytes: Vec<u8> = (0..KEY).map_while(byte).collect();
    Ok(LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &bytes).ok().context("not a key")?))
}

struct Lane {
    session: u32,
    seal: LessSafeKey,
    open: LessSafeKey,
    /// As a co-host we only learn it from the first packet of the hostmaster.
    to: Option<SocketAddr>,
    sent: u64,
    seen: u64,
}

/// Something that was said, still packed.
pub struct Packet {
    /// The key of their PodBooth.
    pub from: String,
    /// Another one is another connection, whose numbers begin anew.
    pub session: u32,
    pub number: u64,
    pub body: Vec<u8>,
}

/// To and from everyone whose voice is on.
pub struct Voices {
    socket: UdpSocket,
    lanes: Mutex<BTreeMap<String, Lane>>,
}

impl Voices {
    /// At the same number as the connections, if that is free.
    pub(crate) fn open(at: SocketAddr) -> Result<Self> {
        let socket = UdpSocket::bind(at).or_else(|_| UdpSocket::bind((at.ip(), 0))).context("voices have no port")?;
        socket.set_nonblocking(true)?;
        Ok(Self { socket, lanes: Mutex::default() })
    }

    pub(crate) fn port(&self) -> Result<u16> {
        Ok(self.socket.local_addr()?.port())
    }

    pub(crate) fn add(&self, who: &str, keys: &Keys) -> Result<()> {
        let (seal, open) = (key(&keys.ours)?, key(&keys.theirs)?);
        lock(&self.lanes).insert(who.to_owned(), Lane { session: keys.session, seal, open, to: None, sent: 0, seen: 0 });
        Ok(())
    }

    pub(crate) fn aim(&self, who: &str, ip: IpAddr, port: u16) {
        if let Some(lane) = lock(&self.lanes).get_mut(who) {
            lane.to = Some(SocketAddr::new(ip, port));
        }
    }

    /// Only that of this connection: a newer one may have taken its place.
    pub(crate) fn remove(&self, who: &str, session: u32) {
        lock(&self.lanes).retain(|id, lane| id != who || lane.session != session);
    }

    /// Everyone whose voice is on, by the key of their PodBooth.
    pub fn people(&self) -> Vec<String> {
        lock(&self.lanes).keys().cloned().collect()
    }

    pub fn send(&self, to: &str, body: &[u8]) {
        let mut lanes = lock(&self.lanes);
        let Some(lane) = lanes.get_mut(to) else { return };
        let Some(address) = lane.to else { return };
        lane.sent += 1;
        let mut all = lane.session.to_be_bytes().to_vec();
        all.extend(lane.sent.to_be_bytes());
        let Ok(nonce) = Nonce::try_assume_unique_for_key(&all) else { return };
        let mut sealed = body.to_vec();
        if lane.seal.seal_in_place_append_tag(nonce, Aad::empty(), &mut sealed).is_ok() {
            all.extend(sealed);
            // What doesn't get through is missing, as on the way.
            let _ = self.socket.send_to(&all, address);
        }
    }

    /// What came since the last call. Anything that isn't from one of them is dropped unseen.
    pub fn receive(&self) -> Vec<Packet> {
        let (mut got, mut bytes) = (Vec::new(), [0; LONGEST]);
        for _ in 0..MOST {
            match self.socket.recv_from(&mut bytes) {
                Ok((length, from)) => got.extend(self.unpack(&mut bytes[..length], from)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                // Windows tells here that an earlier packet found nobody.
                Err(_) => {}
            }
        }
        got
    }

    fn unpack(&self, bytes: &mut [u8], address: SocketAddr) -> Option<Packet> {
        let (head, sealed) = bytes.split_at_mut_checked(HEAD)?;
        let session = u32::from_be_bytes(head.get(..4)?.try_into().ok()?);
        let number = u64::from_be_bytes(head.get(4..)?.try_into().ok()?);
        let nonce = Nonce::try_assume_unique_for_key(head).ok()?;
        let mut lanes = lock(&self.lanes);
        let (who, lane) = lanes.iter_mut().find(|(_, lane)| lane.session == session)?;
        let body = lane.open.open_in_place(nonce, Aad::empty(), sealed).ok()?.to_vec();
        // Old ones, sent again by somebody else, must not lead our voice to them.
        if number > lane.seen {
            (lane.seen, lane.to) = (number, Some(address));
        }
        Some(Packet { from: who.clone(), session, number, body })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_the_right_one_is_heard() {
        let open = || Voices::open("127.0.0.1:0".parse().unwrap()).unwrap();
        let (host, alex, stranger) = (open(), open(), open());
        let at = |v: &Voices| v.socket.local_addr().unwrap();
        let wait = || std::thread::sleep(Duration::from_millis(50));
        let keys = Keys::new().unwrap();
        host.add("alex", &keys).unwrap();
        alex.add("host", &Keys { session: keys.session, ours: keys.theirs.clone(), theirs: keys.ours.clone() }).unwrap();
        // Alex can't send before the hostmaster was heard.
        alex.send("host", b"early");
        host.aim("alex", at(&alex).ip(), at(&alex).port());
        host.send("alex", b"hello");
        wait();
        let got = alex.receive();
        assert_eq!((got.len(), got[0].from.as_str(), got[0].number, got[0].body.as_slice()), (1, "host", 1, &b"hello"[..]));
        alex.send("host", b"hi");
        wait();
        assert_eq!(host.receive()[0].body, b"hi");
        // Someone who knows the number of the lane, but not the keys, and then the very packet of before.
        stranger.add("host", &Keys { session: keys.session, ..Keys::new().unwrap() }).unwrap();
        stranger.aim("host", at(&host).ip(), at(&host).port());
        stranger.send("host", b"let me in");
        stranger.socket.send_to(&[7; 5], at(&host)).unwrap();
        stranger.socket.send_to(&[0; 900], at(&host)).unwrap();
        wait();
        assert!(host.receive().is_empty());
        assert_eq!(lock(&host.lanes)["alex"].to, Some(at(&alex)));
        // An older connection ends after the new one began.
        host.remove("alex", keys.session.wrapping_add(1));
        assert_eq!(host.people(), ["alex"]);
        host.remove("alex", keys.session);
        assert!(host.people().is_empty());
        assert!(key("no key").is_err());
    }
}
