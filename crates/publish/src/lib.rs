// SPDX-License-Identifier: GPL-3.0-or-later
//! Bringing episodes to a server: by HTTPS PUT, SFTP or SCP. There is no unencrypted way.
#![forbid(unsafe_code)]

mod feed;
mod https;
mod ssh;

pub use feed::feed;
pub use https::{check_public, get, get_with};

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub const FEED: &str = "feed.xml";
const KEYCHAIN: &str = "Mcaster1PodBooth";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    #[default]
    Sftp,
    Scp,
    Https,
}

impl Method {
    pub const ALL: [Self; 3] = [Self::Sftp, Self::Scp, Self::Https];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sftp => "SFTP",
            Self::Scp => "SCP",
            Self::Https => "HTTPS PUT",
        }
    }
}

/// Where a show goes. Holds no password: that is in the system's keychain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub method: Method,
    /// A host name; for HTTPS the address of the folder.
    pub address: String,
    /// 0 is the usual one. Not for HTTPS, where it is part of the address.
    pub port: u16,
    /// Empty with HTTPS: the secret is sent as a token.
    pub user: String,
    /// On the server. Not for HTTPS.
    pub folder: String,
    /// File of a private key, instead of a password.
    pub key: Option<PathBuf>,
    /// Where listeners find that folder.
    pub public_url: String,
    /// Certificate of an authority of one's own, as a PEM file.
    pub authority: Option<PathBuf>,
}

impl Server {
    pub fn check(&self) -> Result<()> {
        match self.method {
            Method::Https => {
                ensure!(self.address.starts_with("https://"), "the address must start with https://");
                ensure!(!self.address.contains('@'), "the password doesn't belong in the address");
            }
            _ => {
                let fine = |c: char| c.is_ascii_alphanumeric() || ".-:_".contains(c);
                ensure!(
                    !self.address.is_empty() && self.address.chars().all(fine),
                    "enter the name of the server, such as example.com"
                );
                ensure!(!self.user.is_empty(), "enter the user name");
            }
        }
        let public = self.public_url.starts_with("https://") || self.public_url.starts_with("http://");
        ensure!(public, "the public address must start with https://");
        Ok(())
    }

    pub fn public(&self, name: &str) -> String {
        format!("{}/{name}", self.public_url.trim_end_matches('/'))
    }

    fn entry(&self) -> Result<keyring::Entry> {
        let account = format!("{}:{}@{}:{}", self.method.label(), self.user, self.address, self.port);
        keyring::Entry::new(KEYCHAIN, &account).context("opening the keychain")
    }

    pub fn save_secret(&self, secret: &Secret) -> Result<()> {
        self.entry()?.set_password(&secret.0).context("saving the password in the keychain")
    }

    pub fn saved_secret(&self) -> Option<Secret> {
        self.entry().ok()?.get_password().ok().map(Secret)
    }
}

/// A password, a token, or the passphrase of a key. Can't be printed by accident.
#[derive(Clone, Default, PartialEq)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Upload {
    pub path: PathBuf,
    pub name: String,
    pub mime: &'static str,
}

#[derive(Debug)]
pub enum Failure {
    /// Never seen before. The user has to compare the fingerprint.
    UnknownHost {
        fingerprint: String,
    },
    Other(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(e: E) -> Self {
        Self::Other(e.into())
    }
}

/// How SSH servers are recognized.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    /// Our own list of known servers.
    pub known_hosts: PathBuf,
    /// The fingerprint that the user has just accepted.
    pub accepted: Option<String>,
}

/// Part of everything, from 0 to 1, and whether the connection is lost at the moment. Returning false stops the upload.
pub type Progress<'a> = &'a mut dyn FnMut(f32, bool) -> bool;

/// Seconds before each new try, as long as no try gets further than the one before.
const PAUSES: [u64; 7] = [1, 2, 5, 10, 20, 30, 60];

/// Sends the files one after the other, and returns only when the server has confirmed the last.
/// When the connection breaks, it connects again. SFTP goes on where it was; the others send that file anew.
/// Blocks, so not for the UI thread.
pub fn upload(server: &Server, secret: &Secret, trust: &Trust, files: &[Upload], progress: Progress) -> Result<(), Failure> {
    server.check()?;
    for file in files {
        let safe = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        let good = file.name.chars().all(safe) && !file.name.starts_with(['.', '-']) && !file.name.is_empty();
        if !good {
            return Err(anyhow::anyhow!("\"{}\" is no safe file name", file.name).into());
        }
    }
    let mut sizes = Vec::new();
    for file in files {
        sizes.push(size(&file.path)?);
    }
    let mut count = Count { total: sizes.iter().sum(), sent: 0, most: 0, canceled: false, progress };
    let (mut done, mut tries) = (0, 0);
    loop {
        let before = count.most;
        let result = match server.method {
            Method::Https => https::upload(server, secret, files, &mut done, &mut count).map_err(Failure::Other),
            Method::Sftp | Method::Scp => ssh::upload(server, secret, trust, files, &mut done, &mut count),
        };
        let error = match result {
            Ok(()) => return Ok(()),
            Err(Failure::Other(e)) if count.most > 0 && !count.canceled && lost(&e) => e,
            Err(e) => return Err(e),
        };
        tries = if count.most > before { 0 } else { tries + 1 };
        let Some(pause) = PAUSES.get(tries) else { return Err(error.into()) };
        count.wait(Duration::from_secs(*pause))?;
        count.sent = sizes.iter().take(done).sum();
    }
}

/// Whether only the connection is to blame, and not what the server thinks of us or the file.
fn lost(error: &anyhow::Error) -> bool {
    use russh_sftp::client::error::Error as Sftp;
    let sftp = |e: &Sftp| !matches!(e, Sftp::Status(_) | Sftp::Limited(_));
    error.chain().any(|e| {
        if let Some(e) = e.downcast_ref::<std::io::Error>() {
            let inner = e.get_ref().and_then(|e| e.downcast_ref::<Sftp>());
            let here = matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied);
            return inner.map_or(!here, sftp);
        }
        if let Some(e) = e.downcast_ref::<ureq::Error>() {
            return match e {
                ureq::Error::Io(e) => !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied),
                ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => true,
                _ => false,
            };
        }
        if let Some(e) = e.downcast_ref::<russh::Error>() {
            use russh::Error as E;
            return matches!(
                e,
                E::IO(_)
                    | E::Disconnect
                    | E::HUP
                    | E::SendError
                    | E::RecvError
                    | E::ConnectionTimeout
                    | E::KeepaliveTimeout
                    | E::InactivityTimeout
            );
        }
        e.downcast_ref::<Sftp>().is_some_and(sftp)
    })
}

/// Finds out whether the server lets us in, without sending anything.
pub fn greet(server: &Server, secret: &Secret, trust: &Trust) -> Result<(), Failure> {
    server.check()?;
    match server.method {
        Method::Https => Ok(https::greet(server, secret, "feed.xml")?),
        Method::Sftp | Method::Scp => ssh::greet(server, secret, trust),
    }
}

fn size(path: &Path) -> Result<u64> {
    Ok(std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?.len())
}

struct Count<'a> {
    total: u64,
    sent: u64,
    /// The furthest of all tries.
    most: u64,
    canceled: bool,
    progress: Progress<'a>,
}

impl Count<'_> {
    fn add(&mut self, bytes: usize) -> Result<()> {
        self.skip(bytes as u64);
        self.tell(false)
    }

    /// What the server already has.
    fn skip(&mut self, bytes: u64) {
        self.sent += bytes;
        self.most = self.most.max(self.sent);
    }

    fn tell(&mut self, lost: bool) -> Result<()> {
        // A file that grew meanwhile, or is sent anew, must not count as more than everything.
        self.canceled |= !(self.progress)((self.sent as f32 / self.total.max(1) as f32).min(1.0), lost);
        ensure!(!self.canceled, "canceled");
        Ok(())
    }

    fn wait(&mut self, pause: Duration) -> Result<()> {
        let end = Instant::now() + pause;
        while Instant::now() < end {
            self.tell(true)?;
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}
