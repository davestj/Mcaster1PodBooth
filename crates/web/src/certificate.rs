// SPDX-License-Identifier: GPL-3.0-or-later
//! A certificate that PodBooth signs itself, for this computer and its network. The internet sees the one of nginx.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use jiff::{Timestamp, ToSpan, ZonedDateTime as Zoned};
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde::{Deserialize, Serialize};

use crate::{Shared, own_address};

const CERTIFICATE: &str = "web-certificate.pem";
const KEY: &str = "web-key.pem";
/// Systems refuse certificates that are valid for much longer than a year.
const DAYS: i64 = 395;
const RENEW: i64 = 30;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Made {
    names: Vec<String>,
    /// In seconds since 1970.
    until: i64,
}

/// The one from last time, so that a browser asks only once, unless a name is missing or its time is over.
pub fn load(shared: &Shared) -> Result<Arc<ServerConfig>> {
    let config = shared.config();
    let mut names = vec!["localhost".to_owned(), "127.0.0.1".to_owned()];
    if config.network {
        names.extend(own_address().map(|a| a.to_string()));
    }
    if !config.name.is_empty() {
        names.push(config.name.clone());
    }
    let (certificate, key) = (shared.folder.join(CERTIFICATE), shared.folder.join(KEY));
    let now = Timestamp::now().as_second();
    let good = names.iter().all(|n| config.certificate.names.contains(n)) && now < config.certificate.until - RENEW * 86_400;
    if !(good && certificate.is_file() && key.is_file()) {
        let until = now + DAYS * 86_400;
        make(&names, &certificate, &key)?;
        shared.change(|c| c.certificate = Made { names, until })?;
    }
    let chain = vec![CertificateDer::from_pem_file(&certificate).context("reading PodBooth's own certificate")?];
    let key = PrivateKeyDer::from_pem_file(&key).context("reading the key of PodBooth's own certificate")?;
    #[allow(deprecated)]
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ServerConfig::builder_with_provider(ring).with_safe_default_protocol_versions()?;
    let mut tls = tls.with_no_client_auth().with_single_cert(chain, key)?;
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(tls))
}

fn make(names: &[String], certificate: &Path, key: &Path) -> Result<()> {
    let mut params = CertificateParams::new(names.to_vec())?;
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, "Mcaster1PodBooth on this computer");
    let day = |d: Zoned| rcgen::date_time_ymd(d.year().into(), d.month().unsigned_abs(), d.day().unsigned_abs());
    let today = Zoned::now();
    params.not_before = day(today.checked_sub(1.day())?);
    params.not_after = day(today.checked_add(DAYS.days())?);
    let pair = KeyPair::generate()?;
    let made = params.self_signed(&pair)?;
    private(key, &pair.serialize_pem())?;
    fs::write(certificate, made.pem()).with_context(|| format!("writing {}", certificate.display()))
}

/// Only for the user of this computer, from the first byte on.
pub fn private(path: &Path, text: &str) -> Result<()> {
    let _ = fs::remove_file(path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).with_context(|| format!("writing {}", path.display()))?;
    Ok(std::io::Write::write_all(&mut file, text.as_bytes())?)
}
