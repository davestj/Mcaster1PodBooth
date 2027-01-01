// SPDX-License-Identifier: GPL-3.0-or-later
//! Two computers meet over a real network, without a window. Start the co-host first, then the hostmaster with the address that
//! the co-host prints: `meet <folder> cohost <seconds>` and `meet <folder> hostmaster <seconds> [<address>]`.
//! With `search` instead of an address it takes the first one that it finds, and without either only whom it knows. It says yes to the number by itself, so only use it for tests.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use podbooth_net::{Desk, Link, Net, Role, Roll};

fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    let folder = words.next().context("a folder is needed")?;
    let role = match words.next().as_deref() {
        Some("hostmaster") => Role::Hostmaster,
        Some("cohost") => Role::Cohost,
        _ => bail!("hostmaster or cohost?"),
    };
    let seconds: f64 = words.next().context("for how many seconds?")?.parse()?;
    let begun = Instant::now();
    let say = |text: &str| println!("{:6.2} s  {text}", begun.elapsed().as_secs_f64());
    let mut net = Net::new(Path::new(&folder), false);
    net.set(|c| (c.on, c.role) = (true, role));
    ensure!(net.problem.is_none(), "{:?}", net.problem);
    say(&format!("\"{}\" listens at port {}", net.config().name, net.port().context("no port")?));
    let (mut search, mut joined) = (false, 0.0);
    match words.next().as_deref() {
        Some("search") => search = true,
        Some(address) => net.connect_to(address)?,
        None => {}
    }
    let (mut told, mut wrote) = (Vec::<String>::new(), false);
    while begun.elapsed().as_secs_f64() < seconds {
        if let Some(pairing) = net.pairing().filter(|p| !p.answered) {
            say(&format!("\"{}\" asks to connect. The number is {}", pairing.name, pairing.code));
            net.answer(true);
        }
        let mut now = Vec::new();
        for booth in net.booths() {
            if search && !booth.paired && booth.link == Link::New {
                say(&format!("found \"{}\" by itself, connecting", booth.name));
                joined = begun.elapsed().as_secs_f64();
                net.connect(&booth.id);
                search = false;
            }
            now.push(format!("\"{}\" {}: {:?}", booth.name, if booth.paired { "known" } else { "found" }, booth.link));
            if role == Role::Hostmaster && booth.paired {
                let script = format!("Hello {}, this comes from {}.", booth.name, net.config().name);
                let desk = Desk { person: booth.name.clone(), script: Some(script), speed: 130.0, size: 5.5, ..Desk::default() };
                net.share(vec![(booth.id, desk, Roll::new(0.0, false))]);
                if booth.link == Link::Connected && !wrote {
                    say(&format!("connected after {:.2} s", begun.elapsed().as_secs_f64() - joined));
                    net.say(None, "Can you read me?");
                    wrote = true;
                }
            }
        }
        if let Some(part) = net.part() {
            now.push(format!("script from the hostmaster: {}", part.desk.script.unwrap_or_default()));
        }
        now.push(format!("hostmaster: {:?}", net.hostmaster()));
        for message in net.chat().0 {
            if role == Role::Cohost && !wrote && message.text == "Can you read me?" {
                net.say(None, "Loud and clear.");
                wrote = true;
            }
            now.push(format!("chat: {}", message.text));
        }
        now.extend(net.news().into_iter().map(|n| format!("news: {}", n.text)));
        for line in &now {
            if !told.contains(line) {
                say(line);
            }
        }
        told = now;
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
