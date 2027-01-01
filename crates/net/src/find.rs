// SPDX-License-Identifier: GPL-3.0-or-later
//! Booths announce themselves in the local network, as printers do. We listen and never probe other devices.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use anyhow::Result;
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::{Found, Inner, Role, lock, tidy};

const KIND: &str = "_podcasternet._tcp.local.";
const MOST: usize = 50;

pub struct Finder {
    daemon: ServiceDaemon,
}

impl Finder {
    pub fn start(inner: &Arc<Inner>, port: u16, here: bool) -> Result<Self> {
        let daemon = ServiceDaemon::new()?;
        if here {
            daemon.disable_interface(IfKind::All)?;
            daemon.enable_interface(IfKind::LoopbackV4)?;
        }
        let config = inner.config();
        let label = format!("podbooth-{}", &inner.me[..16]);
        let role = if config.role == Role::Hostmaster { "hostmaster" } else { "cohost" };
        let about = [("id", inner.me.as_str()), ("name", config.name.as_str()), ("role", role)];
        let me = ServiceInfo::new(KIND, &label, &format!("{label}.local."), "", port, &about[..])?.enable_addr_auto();
        daemon.register(me)?;
        let events = daemon.browse(KIND)?;
        let inner = inner.clone();
        // Ends when the daemon does.
        std::thread::Builder::new().name("find booths".into()).spawn(move || {
            while let Ok(event) = events.recv() {
                match event {
                    ServiceEvent::ServiceResolved(it) => {
                        let text = |key| it.get_property_val_str(key).unwrap_or_default();
                        let id = text("id").to_owned();
                        if id == inner.me || id.len() != 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
                            continue;
                        }
                        let mut addresses: Vec<Ipv4Addr> = it.get_addresses_v4().into_iter().collect();
                        addresses.sort_by_key(|a| (a.is_loopback(), a.is_link_local(), *a));
                        let found = Found {
                            full: it.fullname.clone(),
                            name: tidy(text("name")),
                            hostmaster: text("role") == "hostmaster",
                            addresses: addresses.into_iter().take(4).map(|a| SocketAddr::from((a, it.port))).collect(),
                        };
                        let mut all = lock(&inner.found);
                        if all.len() < MOST || all.contains_key(&id) {
                            all.insert(id, found);
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, full) => lock(&inner.found).retain(|_, f| f.full != full),
                    _ => continue,
                }
                inner.changed();
            }
        })?;
        Ok(Self { daemon })
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // Says goodbye to the others. It ends with the program if this doesn't reach it.
        let _ = self.daemon.shutdown();
    }
}
