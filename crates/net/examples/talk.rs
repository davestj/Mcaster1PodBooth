// SPDX-License-Identifier: GPL-3.0-or-later
//! A co-host who only chats, for pictures and for trying things out. Set up the folder with the example `pair` first:
//! `cargo run -p podbooth-net --example talk -- <co-host> <seconds> "Hello" "How are you?"`

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use podbooth_net::Net;

fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    let net = Net::new(Path::new(&words.next().context("which folder?")?), true);
    let seconds = words.next().context("how long?")?.parse()?;
    for text in words {
        net.say(None, &text);
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        std::thread::sleep(Duration::from_millis(200));
    }
    for m in net.chat().0 {
        println!("{}: {}", m.name, m.text);
    }
    Ok(())
}
