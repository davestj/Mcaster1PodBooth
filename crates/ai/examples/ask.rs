// SPDX-License-Identifier: GPL-3.0-or-later
//! `ask [address] MODEL QUESTION`: loads a model with its character, asks one question, and tells how long both took.

use std::time::Instant;

use podbooth_ai::{HERE, Line, Role, ask, load, models};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (address, model, question) = match args.as_slice() {
        [model, question] => (HERE, model, question),
        [address, model, question] => (address.as_str(), model, question),
        _ => anyhow::bail!("ask [address] MODEL QUESTION"),
    };
    println!("{} models at {address}", models(address)?.len());
    let start = Instant::now();
    let character = load(address, model)?;
    println!("loaded in {:.1} s, {} letters of character", start.elapsed().as_secs_f32(), character.chars().count());
    let start = Instant::now();
    let about = format!("{character}\n\nAnswer in one to three short sentences. You are an AI and never claim to be a human.");
    let answer = ask(address, model, &[Line::new(Role::System, about), Line::new(Role::User, question)])?;
    println!("{answer}\nin {:.1} s", start.elapsed().as_secs_f32());
    Ok(())
}
