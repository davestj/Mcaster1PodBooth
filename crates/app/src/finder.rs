// SPDX-License-Identifier: GPL-3.0-or-later
//! Looks for TVs in the network that the Mac can use as a screen. It only listens to what they announce by themselves.

use std::net::{IpAddr, UdpSocket};

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, instance_name_unescaped};

const AIRPLAY: &str = "_airplay._tcp.local.";

pub struct Finder {
    daemon: ServiceDaemon,
    events: Receiver<ServiceEvent>,
    /// Name in full, and the one people know.
    found: Vec<(String, String)>,
}

impl Finder {
    pub fn start() -> Option<Self> {
        let daemon = ServiceDaemon::new().ok()?;
        let events = daemon.browse(AIRPLAY).ok()?;
        Some(Self { daemon, events, found: Vec::new() })
    }

    pub fn names(&mut self) -> Vec<String> {
        while let Ok(event) = self.events.try_recv() {
            match event {
                ServiceEvent::ServiceResolved(it) => {
                    let shows = it.get_property_val_str("features").is_some_and(shows_pictures);
                    let me = it.get_addresses_v4().into_iter().any(|a| is_me(a.into()));
                    let name: String =
                        instance_name_unescaped(&it.fullname).chars().filter(|c| !c.is_control()).take(60).collect();
                    let known = self.found.iter().any(|(full, _)| *full == it.fullname);
                    if shows && !me && !known && !name.is_empty() && self.found.len() < 20 {
                        self.found.push((it.fullname.clone(), name));
                    }
                }
                ServiceEvent::ServiceRemoved(_, full) => self.found.retain(|(f, _)| *f != full),
                _ => {}
            }
        }
        let mut names: Vec<String> = self.found.iter().map(|(_, name)| name.clone()).collect();
        names.sort();
        names
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // It ends by itself with the program if this doesn't reach it.
        let _ = self.daemon.shutdown();
    }
}

/// Bit 7 says that a device takes the picture of a screen. Speakers don't have it.
fn shows_pictures(features: &str) -> bool {
    let low = features.split(',').next().unwrap_or_default().trim().trim_start_matches("0x");
    u64::from_str_radix(low, 16).is_ok_and(|bits| bits & 0x80 != 0)
}

/// The system answers from the address itself only when that is ours. Nothing is sent.
fn is_me(address: IpAddr) -> bool {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).and_then(|s| s.connect((address, 9)).map(|()| s));
    socket.and_then(|s| s.local_addr()).is_ok_and(|a| a.ip() == address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speaker_is_no_screen() {
        assert!(shows_pictures("0x7F8AD0,0x38BCB46")); // a Samsung TV
        assert!(!shows_pictures("0x445F8A00,0x801C340")); // a Sonos speaker
        assert!(!shows_pictures("") && !shows_pictures("nonsense"));
        assert!(is_me(IpAddr::from([127, 0, 0, 1])) && !is_me(IpAddr::from([192, 0, 2, 1])));
    }
}
