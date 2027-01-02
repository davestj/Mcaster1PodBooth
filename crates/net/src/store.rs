// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the settings are. Those of a hostmaster belong to the whole computer, as a show has only one, and everything else to
//! its user. The key that proves who we are always stays with the user.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::{Config, Role};

const OWN: &str = "net.toml";
const SHARED: &str = "hostmaster.toml";

#[derive(Debug, Clone)]
pub struct Store {
    pub own: PathBuf,
    /// Of the whole computer, if there is such a folder. Its installer makes it.
    shared: Option<PathBuf>,
}

impl Store {
    pub fn new(own: &Path, shared: Option<&Path>) -> Self {
        Self { own: own.to_owned(), shared: shared.map(Path::to_owned) }
    }

    /// The file in the shared folder, if it is ours. Others could have put one there.
    fn shared(&self) -> Option<PathBuf> {
        let file = self.shared.as_ref()?.join(SHARED);
        let about = std::fs::symlink_metadata(&file).ok().filter(std::fs::Metadata::is_file)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if std::fs::metadata(&self.own).ok()?.uid() != about.uid() {
                return None;
            }
        }
        #[cfg(not(unix))]
        let _ = about;
        Some(file)
    }

    pub fn load(&self) -> Result<Config> {
        let file = self.own.join(OWN);
        let own: Config = if file.exists() { podbooth_core::load(&file)? } else { Config::default() };
        match self.shared().filter(|_| own.role == Role::Hostmaster) {
            Some(shared) => podbooth_core::load(&shared),
            None => Ok(own),
        }
    }

    pub fn save(&self, config: &Config) -> Result<()> {
        std::fs::create_dir_all(&self.own).with_context(|| format!("making {}", self.own.display()))?;
        let file = self.own.join(OWN);
        if config.role == Role::Hostmaster && self.share(config).is_ok() {
            // Only says where to look.
            return podbooth_core::save(&file, &toml::Table::from_iter([("role".to_owned(), "hostmaster".into())]));
        }
        podbooth_core::save(&file, config)
    }

    /// Everyone may write in that folder, so nothing that is there already is trusted or written into.
    fn share(&self, config: &Config) -> Result<()> {
        let folder = self.shared.as_ref().filter(|f| f.is_dir()).context("there is no such folder")?;
        let (file, new) = (folder.join(SHARED), folder.join(format!("{SHARED}.{}", std::process::id())));
        anyhow::ensure!(self.shared().is_some() || std::fs::symlink_metadata(&file).is_err(), "it belongs to somebody else");
        podbooth_web::private(&new, &toml::to_string_pretty(config)?)?;
        let moved = std::fs::rename(&new, &file);
        if moved.is_err() {
            let _ = std::fs::remove_file(&new);
        }
        Ok(moved?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hostmaster_is_kept_for_the_computer_and_a_cohost_for_the_user() {
        let at = std::env::temp_dir().join(format!("podbooth-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let (own, shared) = (at.join("home"), at.join("etc"));
        let store = Store::new(&own, Some(&shared));
        assert_eq!(store.load().unwrap(), Config::default());
        // Without an installer there is no folder for all, and everything stays with the user.
        let mut config = Config { name: "Main".into(), role: Role::Hostmaster, port: 8123, ..Config::default() };
        store.save(&config).unwrap();
        assert!(!shared.exists() && store.load().unwrap() == config);

        std::fs::create_dir_all(&shared).unwrap();
        store.save(&config).unwrap();
        assert_eq!(std::fs::read_to_string(own.join(OWN)).unwrap().trim(), "role = \"hostmaster\"");
        assert!(store.load().unwrap() == config && Store::new(&own, None).load().unwrap().port == 0);
        assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 1, "nothing is left behind");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(shared.join(SHARED)).unwrap().permissions().mode() & 0o777, 0o600);
        }

        // As a co-host the user's own file counts again.
        (config.role, config.name) = (Role::Cohost, "Laptop".into());
        store.save(&config).unwrap();
        assert!(store.load().unwrap() == config);
        // A link that somebody put there is neither read nor written to.
        #[cfg(unix)]
        {
            let (file, victim) = (shared.join(SHARED), at.join("victim"));
            std::fs::remove_file(&file).unwrap();
            std::fs::write(&victim, "mine").unwrap();
            std::os::unix::fs::symlink(&victim, &file).unwrap();
            config.role = Role::Hostmaster;
            store.save(&config).unwrap();
            assert!(store.load().unwrap() == config && std::fs::read_to_string(&victim).unwrap() == "mine");
        }
        std::fs::remove_dir_all(at).unwrap();
    }
}
