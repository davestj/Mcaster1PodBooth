// SPDX-License-Identifier: GPL-3.0-or-later
//! The web server inside PodBooth: an admin area for this computer, and what nginx shows to the internet.
#![forbid(unsafe_code)]

mod certificate;
mod door;
mod login;
mod pages;
mod proxy;
mod site;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub use certificate::private;
pub use proxy::{Finding, name as check_name};

/// Where a free port is looked for.
pub const PORTS: RangeInclusive<u16> = 8000..=9999;
pub const SHORTEST: usize = 10;

/// What is remembered. Holds no password, only what one can be checked with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub on: bool,
    /// Others in the network may connect too, nginx on another computer among them.
    pub network: bool,
    /// Found once and then kept, as nginx points to it. 0 until then.
    pub port: u16,
    pub password: String,
    /// What the show is called in the internet, such as studio.example.com.
    pub name: String,
    /// nginx runs on another computer.
    pub elsewhere: bool,
    /// When the public address last passed the test.
    pub tested: String,
    certificate: certificate::Made,
}

/// What the pages tell about PodBooth.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub version: &'static str,
    pub show: String,
    pub episode: String,
    pub recording: bool,
}

/// Shared by the window and the server.
#[derive(Clone)]
pub struct Shared {
    folder: PathBuf,
    config: Arc<Mutex<Config>>,
    info: Arc<Mutex<Info>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

const FILE: &str = "web.toml";

impl Shared {
    pub fn load(folder: &Path) -> Result<Self> {
        let file = folder.join(FILE);
        let config = if file.exists() { podbooth_core::load(&file)? } else { Config::default() };
        Ok(Self::new(folder, config))
    }

    pub fn new(folder: &Path, config: Config) -> Self {
        Self { folder: folder.to_owned(), config: Arc::new(Mutex::new(config)), info: Arc::default() }
    }

    pub fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    pub fn change(&self, change: impl FnOnce(&mut Config)) -> Result<()> {
        let mut config = lock(&self.config);
        let mut new = config.clone();
        change(&mut new);
        if new != *config {
            // Before the first show there is no folder yet.
            std::fs::create_dir_all(&self.folder).with_context(|| format!("making {}", self.folder.display()))?;
            podbooth_core::save(&self.folder.join(FILE), &new)?;
            *config = new;
        }
        Ok(())
    }

    pub fn set_password(&self, password: &str) -> Result<()> {
        ensure!(password.chars().count() >= SHORTEST, "the password needs at least {SHORTEST} characters");
        let hash = login::hash(password)?;
        self.change(|c| c.password = hash)
    }

    pub fn tell(&self, info: Info) {
        *lock(&self.info) = info;
    }

    fn info(&self) -> Info {
        lock(&self.info).clone()
    }
}

/// The server while it runs. Ends when it is dropped.
pub struct Running {
    pub port: u16,
    runtime: Option<tokio::runtime::Runtime>,
}

impl Running {
    pub fn start(shared: &Shared) -> Result<Self> {
        let config = shared.config();
        ensure!(!config.password.is_empty(), "choose a password first");
        let listener = open(config.port, config.network)?;
        let port = listener.local_addr()?.port();
        shared.change(|c| c.port = port)?;
        let tls = certificate::load(shared)?;
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let door = {
            let _inside = runtime.enter();
            door::Door::open(tokio::net::TcpListener::from_std(listener)?, tls)
        };
        runtime.spawn(site::serve(door, shared.clone()));
        Ok(Self { port, runtime: Some(runtime) })
    }

    pub fn admin(&self) -> String {
        format!("http://localhost:{}/admin", self.port)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            // Waits until the port is free again, or a new start would take us for another program.
            runtime.shutdown_timeout(Duration::from_secs(1));
        }
    }
}

/// Opens the port from last time, or looks for a free one if there was none. A port that is taken is never changed
/// silently, because nginx would then point to another program.
pub fn open(port: u16, network: bool) -> Result<TcpListener> {
    let on = if network { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
    if port != 0 {
        ensure!(!answers(port), "another program uses port {port}. End it, or let PodBooth look for another port");
        return TcpListener::bind((on, port)).with_context(|| format!("port {port} can't be opened"));
    }
    let free = PORTS.filter(|p| !answers(*p)).find_map(|p| TcpListener::bind((on, p)).ok());
    free.with_context(|| format!("no port from {} to {} is free", PORTS.start(), PORTS.end()))
}

/// Some systems let two programs open the same port, if one of them only does so for this computer.
fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(200)).is_ok()
}

/// The address that others in the network reach us at. Nothing is sent to find out.
pub fn own_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_unspecified())
}
