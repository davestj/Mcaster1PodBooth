// SPDX-License-Identifier: GPL-3.0-or-later
//! Sets up two folders of PodBooth on this computer as a hostmaster and a co-host who know each other, for pictures
//! and for trying things out: `cargo run -p podbooth-net --example pair -- <hostmaster> <co-host>`

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use podbooth_net::{Net, Role};

fn main() -> Result<()> {
    let mut folders = std::env::args().skip(1);
    let mut open = |name: &str, role| -> Result<Net> {
        let mut net = Net::new(Path::new(&folders.next().context("two folders are needed")?), true);
        net.set(|c| (c.on, c.here, c.role, c.name) = (true, true, role, name.to_owned()));
        ensure!(net.problem.is_none(), "{:?}", net.problem);
        Ok(net)
    };
    let (host, cohost) = (open("Main studio", Role::Hostmaster)?, open("Alex's laptop", Role::Cohost)?);
    host.connect_to(&format!("127.0.0.1:{}", cohost.port().context("no port")?))?;
    for _ in 0..200 {
        for net in [&host, &cohost] {
            if net.pairing().is_some_and(|p| !p.answered) {
                net.answer(true);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
        if let (Some(peer), true) = (host.config().peers.first(), cohost.hostmaster().is_some()) {
            println!("{}", peer.id);
            return Ok(());
        }
    }
    anyhow::bail!("they did not find each other")
}
