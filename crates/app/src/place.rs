// SPDX-License-Identifier: GPL-3.0-or-later
//! Where everything is kept. The installers make these places, and PodBooth makes what is missing:
//!
//! | | Settings | Shows |
//! |---|---|---|
//! | Windows | `Settings\<user>` beside the program | `Shows` beside the program |
//! | macOS, Linux | `~/etc/Mcaster1PodBooth` | `~/PodcastShows/Mcaster1PodBooth` |
//!
//! On macOS and Linux the settings of a hostmaster are in `/etc/Mcaster1PodBooth`, for the whole computer, if an installer made that
//! folder. Shows can be kept in any other folder, see Preferences, Files.

use std::fs::{self, File};
use std::io::Error;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const NAME: &str = "Mcaster1PodBooth";
const SETTINGS: &str = "settings.toml";

pub struct Place {
    pub settings: PathBuf,
    pub shows: PathBuf,
    /// Settings of a hostmaster.
    pub shared: Option<PathBuf>,
    /// Ours as long as this is held.
    _lock: File,
    /// What to tell about a move from an older version.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Home {
    settings: PathBuf,
    shows: PathBuf,
}

fn homes(home: &Path) -> Vec<Home> {
    let own = Home { settings: home.join("etc").join(NAME), shows: home.join("PodcastShows").join(NAME) };
    let user = home.file_name().unwrap_or(home.as_os_str());
    // The second one is for a program that wasn't installed, so that nobody made its folders.
    let program = std::env::current_exe().ok().filter(|_| cfg!(windows)).and_then(|e| e.parent().map(Path::to_owned));
    let beside = program.map(|p| Home { settings: p.join("Settings").join(user), shows: p.join("Shows") });
    beside.into_iter().chain([own]).collect()
}

/// The settings hold the key of this PodBooth, so the folder is only for its user.
fn private_folder(folder: &Path) -> Result<()> {
    let mut make = fs::DirBuilder::new();
    make.recursive(true);
    if let Some(parent) = folder.parent() {
        make.create(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(folder).with_context(|| format!("creating {}", folder.display()))
}

/// Whether we can keep files there. Makes the folder if it is missing.
pub fn try_folder(folder: &Path) -> Result<()> {
    let probe = folder.join(format!(".podbooth-{}", std::process::id()));
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(folder)?;
        fs::write(&probe, "")?;
        fs::remove_file(&probe)
    };
    let more = if cfg!(windows) {
        ". If Windows protects this folder, allow PodBooth in Windows Security, Ransomware protection"
    } else {
        ""
    };
    write().with_context(|| format!("PodBooth can't write to {}{more}", folder.display()))
}

/// The first place that works. One with our settings comes before one without.
fn choose(mut homes: Vec<Home>, old: Option<&Path>) -> Result<Place> {
    let has = |h: &Home| h.settings.join(SETTINGS).exists();
    homes.sort_by_key(|h| !has(h));
    let mut why = None;
    for h in homes {
        let open = || -> Result<File> {
            private_folder(&h.settings)?;
            let lock = podbooth_core::lock(&h.settings)?;
            if !has(&h) {
                try_folder(&h.shows)?;
            }
            Ok(lock)
        };
        match open() {
            Ok(lock) => {
                let note = old.filter(|old| !has(&h) && old.join(SETTINGS).exists()).map(|old| match take_over(old, &h) {
                    Ok(note) => note,
                    Err(e) => format!("The settings of the older version can't be used. {e:#}"),
                });
                // Who chose another folder may have removed this one.
                let _ = fs::create_dir_all(&h.shows);
                return Ok(Place { settings: h.settings, shows: h.shows, shared: None, _lock: lock, note });
            }
            // Another PodBooth has it open: no reason to go elsewhere.
            Err(e) if e.downcast_ref::<Error>().is_none() => return Err(e),
            Err(e) => why = why.or(Some(e)),
        }
    }
    Err(why.unwrap_or_else(|| anyhow::anyhow!("there is no folder for the settings")))
}

/// Older versions kept everything in the music folder. Copies the settings, and brings the shows here.
fn take_over(old: &Path, new: &Home) -> Result<String> {
    // Held until the end, so that no older PodBooth is at work there.
    let free = podbooth_core::lock(old);
    for entry in fs::read_dir(old)?.flatten().filter(|e| e.path().is_file()) {
        let name = entry.file_name();
        if name != SETTINGS && name != "open.lock" {
            fs::copy(entry.path(), new.settings.join(&name)).with_context(|| format!("copying {}", entry.path().display()))?;
        }
    }
    let mut settings: toml::Table = podbooth_core::load(&old.join(SETTINGS))?;
    let shows = old.join("Shows");
    let some = fs::read_dir(&shows).is_ok_and(|mut all| all.next().is_some());
    let mut note = format!("Your settings are in {} now.", new.settings.display());
    if some && !settings.contains_key("library") {
        // All at once or not at all. It only takes the place of an empty folder, and never goes to another disk.
        let moved = free.is_ok() && fs::remove_dir(&new.shows).is_ok() && fs::rename(&shows, &new.shows).is_ok();
        if moved {
            let last =
                settings.get("show").and_then(|s| Path::new(s.as_str()?).strip_prefix(&shows).ok().map(|s| new.shows.join(s)));
            if let Some(last) = last {
                settings.insert("show".into(), last.display().to_string().into());
            }
            note = format!("Your shows are in {} now.", new.shows.display());
        } else {
            settings.insert("library".into(), shows.display().to_string().into());
            note += &format!(" Your shows are still in {}.", shows.display());
        }
    }
    // Last, as it says that the rest is complete.
    podbooth_core::save(&new.settings.join(SETTINGS), &settings)?;
    Ok(note)
}

pub fn find() -> Result<Place> {
    if let Some(folder) = std::env::var_os("MC1PODBOOTH_DIR").map(PathBuf::from) {
        return choose(vec![Home { shows: folder.join("Shows"), settings: folder }], None);
    }
    let dirs = directories::UserDirs::new().context("there is no home folder")?;
    let home = dirs.home_dir();
    let music = dirs.audio_dir().map_or_else(|| home.join("Music"), Path::to_owned);
    let place = choose(homes(home), Some(&music.join(NAME)))?;
    Ok(Place { shared: cfg!(unix).then(|| Path::new("/etc").join(NAME)), ..place })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let at = std::env::temp_dir().join(format!("podbooth-place-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(&at).unwrap();
        at
    }

    fn two(at: &Path) -> [Home; 2] {
        let home = |name: &str| Home { settings: at.join(name).join("Settings"), shows: at.join(name).join("Shows") };
        [home("system"), home("own")]
    }

    #[test]
    fn what_cannot_be_written_is_no_reason_to_give_up() {
        let at = folder("blocked");
        let [first, second] = two(&at);
        let homes = || vec![first.clone(), second.clone()];
        // Nothing can be made in it, as it is a file.
        fs::write(at.join("system"), "").unwrap();
        assert!(choose(vec![first.clone()], None).is_err());
        let place = choose(homes(), None).unwrap();
        assert!(place.settings == second.settings && place.shows.is_dir() && place.note.is_none());
        drop(place);
        podbooth_core::save(&second.settings.join(SETTINGS), &toml::Table::new()).unwrap();

        // An installer made the first place later: we stay where our settings are.
        fs::remove_file(at.join("system")).unwrap();
        let place = choose(homes(), None).unwrap();
        assert_eq!(place.settings, second.settings);
        // Open twice is told, and doesn't lead elsewhere.
        assert!(choose(homes(), None).err().unwrap().to_string().contains("already open"));
        drop(place);
        // Somebody new gets the first place, and what is missing is made.
        fs::remove_dir_all(at.join("own")).unwrap();
        let place = choose(homes(), None).unwrap();
        assert!(place.settings == first.settings && first.shows.is_dir());
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&first.settings).unwrap().permissions()) & 0o777, 0o700);
        fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn older_versions_are_taken_over() {
        let at = folder("older");
        let [new, other] = two(&at);
        let old = at.join("Music");
        let shows = old.join("Shows");
        fs::create_dir_all(shows.join("talk")).unwrap();
        fs::write(shows.join("talk/take.wav"), "sound").unwrap();
        fs::write(old.join("net-key.pem"), "key").unwrap();
        podbooth_core::save(
            &old.join(SETTINGS),
            &toml::Table::from_iter([
                ("scale".into(), 1.25.into()),
                ("show".into(), shows.join("talk").display().to_string().into()),
            ]),
        )
        .unwrap();
        let settings = |home: &Home| podbooth_core::load::<crate::state::Settings>(&home.settings.join(SETTINGS)).unwrap();

        // An older PodBooth is open there: its shows stay, and are found.
        let busy = podbooth_core::lock(&old).unwrap();
        let place = choose(vec![other.clone()], Some(&old)).unwrap();
        assert!(place.note.as_ref().unwrap().contains("still in"));
        assert!(settings(&other).library == Some(shows.clone()) && shows.join("talk/take.wav").exists());
        drop((busy, place));

        // Nobody is there: they come along, whole.
        let place = choose(vec![new.clone()], Some(&old)).unwrap();
        assert!(place.note.as_ref().unwrap().contains("Your shows are in"));
        let now = settings(&new);
        assert!(now.scale == 1.25 && now.library.is_none() && now.show == Some(new.shows.join("talk")));
        assert_eq!(fs::read_to_string(new.shows.join("talk/take.wav")).unwrap(), "sound");
        assert_eq!(fs::read_to_string(new.settings.join("net-key.pem")).unwrap(), "key");
        assert!(!shows.exists());
        drop(place);
        // Once is enough.
        assert!(choose(vec![new], Some(&old)).unwrap().note.is_none());
        fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn places_are_where_they_should_be() {
        let all = homes(Path::new("/home/dave"));
        let own = all.last().unwrap();
        assert_eq!(own.settings, Path::new("/home/dave/etc/Mcaster1PodBooth"));
        assert_eq!(own.shows, Path::new("/home/dave/PodcastShows/Mcaster1PodBooth"));
        if cfg!(windows) {
            assert!(all[0].settings.ends_with("Settings/dave") && all[0].shows.ends_with("Shows"));
        } else {
            assert_eq!(all.len(), 1);
        }
    }
}
