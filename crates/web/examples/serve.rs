// SPDX-License-Identifier: GPL-3.0-or-later
//! The web server alone, to look at its pages: `cargo run -p podbooth-web --example serve -- FOLDER PASSWORD SECONDS`.
use anyhow::{Context, Result};
use podbooth_web::{Info, Running, Shared};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut next = || args.next().context("FOLDER PASSWORD SECONDS");
    let (folder, password, seconds) = (next()?, next()?, next()?.parse()?);
    let shared = Shared::load(folder.as_ref())?;
    shared.set_password(&password)?;
    shared.tell(Info { version: "example", show: "The Veil Between".into(), episode: "The Night Shift".into(), recording: true });
    let server = Running::start(&shared)?;
    println!("{}", server.admin());
    std::thread::sleep(std::time::Duration::from_secs(seconds));
    Ok(())
}
