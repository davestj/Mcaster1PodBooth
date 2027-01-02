// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backstage;
mod booths;
mod cameras;
mod cohost;
mod cover;
mod finder;
mod icons;
mod label;
mod live;
mod parts;
mod place;
mod prefs;
mod prompter;
mod rooms;
mod rundown;
mod screens;
mod state;
mod studio;
#[cfg(test)]
mod tests;
mod theme;
mod together;
mod updates;
mod web;
mod window;
mod wizard;
mod work;

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
Mcaster1PodBooth

  mcaster1podbooth [options]

  --room plan|record|edit|publish
  --input <name>           use this sound input, only for this run
  --output <name>          everything is heard there, only for this run
  --record <seconds>       record at once, then stop
  --size <width>x<height>
  --screenshot <file.png>  save a picture of the window and quit
  --prompter <screen>      show the teleprompter there, in a \"window\", or on the \"web\"; --screenshot is then a picture of it, unless --room is given
  --wizard yes|web           begin with connecting a screen for the teleprompter
  --preferences <page>     begin with that page, such as sound
  --backstage yes          begin with the chat
  --rehearse yes           begin with the clock of the rundown
  --cue <words>            show them on every teleprompter
  --wait <seconds>         take the picture so much later
  --check-updates          tell whether there is a newer version
  --version

MC1PODBOOTH_DIR names a folder for everything. Without it, shows are in PodcastShows/Mcaster1PodBooth in your home folder, on Windows in\nShows beside the program, unless another folder was chosen in Preferences.";

#[derive(Debug, Default)]
pub struct Options {
    pub room: Option<state::Room>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub record: Option<f64>,
    pub size: Option<[f32; 2]>,
    pub screenshot: Option<PathBuf>,
    pub prompter: Option<String>,
    pub wizard: Option<String>,
    pub preferences: Option<prefs::Page>,
    pub backstage: bool,
    pub cue: Option<String>,
    pub rehearse: bool,
    pub wait: f64,
}

fn options() -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--check-updates" => {
                let found = updates::ask().unwrap_or_else(|e| {
                    eprintln!("{e:#}");
                    std::process::exit(1)
                });
                let word = if found.newer { "a newer version" } else { "nothing newer" };
                println!("{word}: {} of {}, this is {}\n{}", found.version, found.date, updates::VERSION, found.notes);
                return Ok(None);
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(None);
            }
            _ => {}
        }
        let value = args.next().ok_or_else(|| format!("{arg}: not understood"))?;
        let wrong = || format!("{arg} {value}: not understood");
        match arg.as_str() {
            "--room" => options.room = Some(state::Room::from_option(&value).ok_or_else(wrong)?),
            "--input" => options.input = Some(value),
            "--output" => options.output = Some(value),
            "--record" => options.record = Some(value.parse().map_err(|_| wrong())?),
            "--size" => {
                let (w, h) = value.split_once('x').ok_or_else(wrong)?;
                options.size = Some([w.parse().map_err(|_| wrong())?, h.parse().map_err(|_| wrong())?]);
            }
            "--preferences" => options.preferences = Some(prefs::Page::from_option(&value).ok_or_else(wrong)?),
            "--backstage" => options.backstage = value == "yes",
            "--rehearse" => options.rehearse = value == "yes",
            "--cue" => options.cue = Some(value),
            "--wait" => options.wait = value.parse().ok().filter(|w| (0.0..=600.0).contains(w)).ok_or_else(wrong)?,
            "--wizard" => options.wizard = Some(value),
            "--prompter" => options.prompter = Some(value),
            "--screenshot" => options.screenshot = Some(value.into()),
            _ => return Err(wrong()),
        }
    }
    Ok(Some(options))
}

fn main() -> ExitCode {
    let result = match options() {
        Ok(None) => return ExitCode::SUCCESS,
        Ok(Some(options)) => window::run(options),
        Err(e) => Err(format!("{e}\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            // Started with a click, nobody would see that.
            if std::env::args_os().len() < 2 && !std::io::stderr().is_terminal() {
                let dialog = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error);
                dialog.set_title("Mcaster1PodBooth can't open").set_description(&message).show();
            }
            ExitCode::FAILURE
        }
    }
}
