// SPDX-License-Identifier: GPL-3.0-or-later
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use ureq::tls::{Certificate, RootCerts, TlsConfig};
use ureq::{Agent, SendBody};

use crate::{Count, Secret, Server, Upload};

/// Deprecated only because it can't agree on keys in the post-quantum way yet. The replacement contains more C.
#[allow(deprecated)]
fn ring() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn agent(authority: Option<&Path>, redirects: u32) -> Result<Agent> {
    let roots = match authority {
        None => RootCerts::PlatformVerifier,
        Some(path) => {
            let pem = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            RootCerts::new_with_certs(&[Certificate::from_pem(&pem).context("the certificate can't be read")?])
        }
    };
    let tls = TlsConfig::builder().root_certs(roots).unversioned_rustls_crypto_provider(ring()).build();
    let config = Agent::config_builder()
        .tls_config(tls)
        .max_redirects(redirects)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)));
    Ok(config.build().new_agent())
}

struct Counted<'a, 'b> {
    file: File,
    count: &'a mut Count<'b>,
}

impl Read for Counted<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buffer)?;
        self.count.add(n).map_err(std::io::Error::other)?;
        Ok(n)
    }
}

fn login(server: &Server, secret: &Secret) -> Option<String> {
    match (server.user.as_str(), secret.0.as_str()) {
        ("", "") => None,
        ("", token) => Some(format!("Bearer {token}")),
        (user, password) => {
            let both = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
            Some(format!("Basic {both}"))
        }
    }
}

const REFUSED: &str = "the server refused the user name, password or token";

/// Asks for a file with our login. Only a refusal counts: the file may not be there yet, and some servers don't tell.
pub fn greet(server: &Server, secret: &Secret, name: &str) -> Result<()> {
    let url = format!("{}/{name}", server.address.trim_end_matches('/'));
    let mut request = agent(server.authority.as_deref(), 0)?.head(&url);
    if let Some(login) = login(server, secret) {
        request = request.header("Authorization", login);
    }
    let status = request.call().with_context(|| format!("asking {}", server.address))?.status().as_u16();
    ensure!(status != 401, REFUSED);
    Ok(())
}

pub fn upload(server: &Server, secret: &Secret, files: &[Upload], done: &mut usize, count: &mut Count) -> Result<()> {
    // No redirects: the password must not travel to another server.
    let agent = agent(server.authority.as_deref(), 0)?;
    let login = login(server, secret);
    for file in files.iter().skip(*done) {
        let url = format!("{}/{}", server.address.trim_end_matches('/'), file.name);
        let bytes = crate::size(&file.path)?;
        let mut body = Counted { file: File::open(&file.path)?, count };
        let mut request = agent.put(&url).header("Content-Type", file.mime).header("Content-Length", bytes.to_string());
        if let Some(login) = &login {
            request = request.header("Authorization", login);
        }
        let response = request.send(SendBody::from_reader(&mut body)).with_context(|| format!("sending {}", file.name))?;
        match response.status().as_u16() {
            200 | 201 | 204 => *done += 1,
            401 | 403 => bail!(REFUSED),
            413 => bail!("{} is larger than the server allows. Its owner can raise the limit", file.name),
            405 | 501 => bail!("the server doesn't accept uploads by PUT at this address"),
            code @ 300..=399 => bail!("the server points to another address (code {code}). Enter that one instead"),
            code @ 502..=504 => {
                let busy = format!("the server can't take {} at the moment (code {code})", file.name);
                return Err(std::io::Error::other(busy).into());
            }
            code => bail!("the server didn't take {} (code {code})", file.name),
        }
    }
    Ok(())
}

/// A short text from a web address, and the code of the answer.
pub fn get(url: &str) -> Result<(u16, String)> {
    get_with(url, &[])
}

pub fn get_with(url: &str, headers: &[(&str, &str)]) -> Result<(u16, String)> {
    let request = headers.iter().fold(agent(None, 0)?.get(url), |r, (name, value)| r.header(*name, *value));
    let mut response = request.call().with_context(|| format!("asking for {url}"))?;
    let status = response.status().as_u16();
    let text = response.body_mut().with_config().limit(1 << 18).read_to_string().context("reading the answer")?;
    Ok((status, text))
}

/// Whether listeners get the whole file at its public address.
pub fn check_public(url: &str, bytes: u64, authority: Option<&Path>) -> Result<()> {
    let response = agent(authority, 5)?.head(url).call().with_context(|| format!("asking for {url}"))?;
    let status = response.status().as_u16();
    ensure!(status == 200, "{url} answers with code {status}");
    let length = response.headers().get("content-length").and_then(|l| l.to_str().ok()?.parse::<u64>().ok());
    match length {
        Some(n) if n != bytes => Err(anyhow!("{url} has {n} bytes instead of {bytes}")),
        _ => Ok(()),
    }
}
