// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use russh::client::{self, Handle};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate, known_hosts, load_secret_key};
use russh_sftp::client::SftpSession;
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{Count, Failure, Method, Secret, Server, Trust, Upload};

enum Host {
    Known,
    /// Has to be accepted first.
    New(PublicKey, String),
    Changed(String),
}

struct Client {
    host: String,
    port: u16,
    trust: Trust,
    found: Arc<Mutex<Option<Host>>>,
}

impl Client {
    fn judge(&self, key: &PublicKeyOrCertificate) -> Result<Host> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            bail!("the server identifies itself with a certificate, which isn't supported yet");
        };
        let print = key.fingerprint(HashAlg::Sha256).to_string();
        let known = known_hosts::known_host_keys_path(&self.host, self.port, &self.trust.known_hosts)?;
        if known.iter().any(|(_, k)| k == key) {
            return Ok(Host::Known);
        }
        // A key of another kind counts as changed too, or changing the kind would avoid the warning.
        Ok(if known.is_empty() { Host::New(key.clone(), print) } else { Host::Changed(print) })
    }
}

impl client::Handler for Client {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        let host = self.judge(key)?;
        let good = match &host {
            Host::Known => true,
            Host::New(_, print) => self.trust.accepted.as_ref() == Some(print),
            Host::Changed(_) => false,
        };
        if let Ok(mut found) = self.found.lock() {
            *found = Some(host);
        }
        Ok(good)
    }
}

pub fn upload(server: &Server, secret: &Secret, trust: &Trust, files: &[Upload], count: &mut Count) -> Result<(), Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let session = connect(server, secret, trust).await?;
        for file in files {
            match server.method {
                Method::Scp => scp(&session, server, file, count).await,
                _ => sftp(&session, server, file, count).await,
            }
            .with_context(|| format!("sending {}", file.name))?;
        }
        let _ = session.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        Ok(())
    })
}

pub fn greet(server: &Server, secret: &Secret, trust: &Trust) -> Result<(), Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let session = connect(server, secret, trust).await?;
        // With SCP there is no way to look around.
        if server.method == Method::Sftp {
            let channel = session.channel_open_session().await?;
            channel.request_subsystem(true, "sftp").await.context("the server offers no SFTP")?;
            let sftp = SftpSession::new(channel.into_stream()).await.context("the server offers no SFTP")?;
            let there = sftp.metadata(place(server, ".")).await;
            there.with_context(|| format!("can't open the folder \"{}\" of the server", server.folder))?;
            let _ = sftp.close().await;
        }
        let _ = session.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        Ok(())
    })
}

async fn connect(server: &Server, secret: &Secret, trust: &Trust) -> Result<Handle<Client>, Failure> {
    let port = if server.port == 0 { 22 } else { server.port };
    let mut config = client::Config::default();
    config.inactivity_timeout = Some(Duration::from_secs(60));
    config.keepalive_interval = Some(Duration::from_secs(15));
    let found = Arc::new(Mutex::new(None));
    let client = Client { host: server.address.clone(), port, trust: trust.clone(), found: found.clone() };
    let connecting = client::connect(Arc::new(config), (server.address.as_str(), port), client);
    let result = tokio::time::timeout(Duration::from_secs(20), connecting).await;
    let host = found.lock().ok().and_then(|mut f| f.take());
    match &host {
        Some(Host::New(_, print)) if trust.accepted.as_ref() != Some(print) => {
            return Err(Failure::UnknownHost { fingerprint: print.clone() });
        }
        Some(Host::Changed(print)) => {
            return Err(anyhow!(
                "{} is not the server it was before. Its key is now {print}. Nothing was sent. If the server was \
                 set up anew, remove its line from {}",
                server.address,
                trust.known_hosts.display()
            )
            .into());
        }
        _ => {}
    }
    let mut session = match result {
        Err(_) => return Err(anyhow!("{} didn't answer", server.address).into()),
        Ok(r) => r.with_context(|| format!("connecting to {}", server.address))?,
    };
    if let Some(Host::New(key, _)) = &host {
        known_hosts::learn_known_hosts_path(&server.address, port, key, &trust.known_hosts).context("remembering the server")?;
    }
    let done = match &server.key {
        Some(path) => {
            let pass = (!secret.0.is_empty()).then_some(secret.0.as_str());
            let key = load_secret_key(path, pass).with_context(|| format!("opening the key {}", path.display()))?;
            let hash = session.best_supported_rsa_hash().await?.flatten();
            session.authenticate_publickey(&server.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await?
        }
        None => session.authenticate_password(&server.user, &secret.0).await?,
    };
    if !done.success() {
        let what = if server.key.is_some() { "key" } else { "password" };
        return Err(anyhow!("the server refused the user name or the {what}").into());
    }
    Ok(session)
}

/// `~/` is where both ways begin anyway.
fn place(server: &Server, name: &str) -> String {
    let folder = server.folder.trim();
    let folder = folder.strip_prefix("~/").unwrap_or(if folder == "~" { "" } else { folder });
    match (folder, folder.trim_end_matches('/')) {
        ("", _) => name.to_owned(),
        (_, folder) => format!("{folder}/{name}"),
    }
}

async fn send(file: &Path, out: &mut (impl AsyncWrite + Unpin), count: &mut Count<'_>) -> Result<()> {
    let mut file = File::open(file).await?;
    let mut buffer = vec![0; 32 * 1024];
    loop {
        let n = file.read(&mut buffer).await?;
        if n == 0 {
            return Ok(out.flush().await?);
        }
        out.write_all(&buffer[..n]).await?;
        count.add(n)?;
    }
}

/// Goes under another name first, so listeners never get half a file.
async fn sftp(session: &Handle<Client>, server: &Server, file: &Upload, count: &mut Count<'_>) -> Result<()> {
    let channel = session.channel_open_session().await?;
    channel.request_subsystem(true, "sftp").await.context("the server offers no SFTP")?;
    let sftp = SftpSession::new(channel.into_stream()).await.context("the server offers no SFTP")?;
    let (path, new) = (place(server, &file.name), place(server, &format!(".{}.part", file.name)));
    let mut out =
        sftp.create(&new).await.with_context(|| format!("can't write in the folder \"{}\" of the server", server.folder))?;
    let work = async {
        send(&file.path, &mut out, count).await?;
        out.shutdown().await?;
        let (there, here) = (sftp.metadata(&new).await?.size, crate::size(&file.path)?);
        ensure!(there == Some(here), "the server has {there:?} bytes instead of {here}");
        if !sftp.posix_rename(&new, &path).await? {
            // An older server, which can't replace a file.
            if sftp.try_exists(&path).await? {
                sftp.remove_file(&path).await?;
            }
            sftp.rename(&new, &path).await?;
        }
        Ok(())
    };
    let result = work.await;
    if result.is_err() {
        let _ = sftp.remove_file(&new).await;
    }
    let _ = sftp.close().await;
    result
}

async fn scp(session: &Handle<Client>, server: &Server, file: &Upload, count: &mut Count<'_>) -> Result<()> {
    let channel = session.channel_open_session().await?;
    let path = place(server, &file.name);
    channel.exec(true, format!("scp -t -- '{}'", path.replace('\'', "'\\''"))).await?;
    let mut stream = channel.into_stream();
    answer(&mut stream).await?;
    stream.write_all(format!("C0644 {} {}\n", crate::size(&file.path)?, file.name).as_bytes()).await?;
    answer(&mut stream).await?;
    send(&file.path, &mut stream, count).await?;
    stream.write_all(&[0]).await?;
    // Comes only after the server has written everything.
    answer(&mut stream).await?;
    stream.shutdown().await?;
    Ok(())
}

async fn answer(stream: &mut (impl AsyncRead + Unpin)) -> Result<()> {
    let code = stream.read_u8().await.context("the server offers no SCP")?;
    if code == 0 {
        return Ok(());
    }
    let mut message = Vec::new();
    while message.len() < 500 {
        match stream.read_u8().await {
            Ok(b'\n') | Err(_) => break,
            Ok(b) => message.push(b),
        }
    }
    bail!("the server says: {}", String::from_utf8_lossy(&message))
}
