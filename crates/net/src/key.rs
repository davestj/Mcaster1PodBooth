// SPDX-License-Identifier: GPL-3.0-or-later
//! What a booth is known by: a key that it makes once and keeps. Nobody vouches for it but the two people who compared
//! their numbers, so each side checks that the other really has its key, and then looks up whose it is.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};
use ring::digest::{SHA256, digest};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::version::TLS13;
use rustls::{ClientConfig, DigitallySignedStruct, DistinguishedName as Names, Error, ServerConfig, SignatureScheme};

const CERTIFICATE: &str = "net-certificate.pem";
const KEY: &str = "net-key.pem";

pub struct Key {
    pub id: String,
    pub server: Arc<ServerConfig>,
    pub client: Arc<ClientConfig>,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The name of a booth among booths.
pub fn id(certificate: &CertificateDer<'_>) -> String {
    hex(digest(&SHA256, certificate).as_ref())
}

impl Key {
    pub fn load(folder: &Path) -> Result<Self> {
        let (certificate, key) = (folder.join(CERTIFICATE), folder.join(KEY));
        if !(certificate.is_file() && key.is_file()) {
            let mut params = CertificateParams::new(Vec::<String>::new())?;
            params.distinguished_name = DistinguishedName::new();
            params.distinguished_name.push(DnType::CommonName, "Mcaster1PodBooth");
            // It is the key that counts. A new one would mean to pair all booths again.
            params.not_before = rcgen::date_time_ymd(2020, 1, 1);
            params.not_after = rcgen::date_time_ymd(2120, 1, 1);
            let pair = KeyPair::generate()?;
            let made = params.self_signed(&pair)?;
            podbooth_web::private(&key, &pair.serialize_pem())?;
            fs::write(&certificate, made.pem()).with_context(|| format!("writing {}", certificate.display()))?;
        }
        let chain = vec![CertificateDer::from_pem_file(&certificate).context("reading the certificate of this booth")?];
        let id = id(&chain[0]);
        let read = || PrivateKeyDer::from_pem_file(&key).context("reading the key of this booth");
        #[allow(deprecated)]
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let anyone = Arc::new(Anyone(ring.clone()));
        let server = ServerConfig::builder_with_provider(ring.clone())
            .with_protocol_versions(&[&TLS13])?
            .with_client_cert_verifier(anyone.clone())
            .with_single_cert(chain.clone(), read()?)?;
        let client = ClientConfig::builder_with_provider(ring)
            .with_protocol_versions(&[&TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(anyone)
            .with_client_auth_cert(chain, read()?)?;
        Ok(Self { id, server: Arc::new(server), client: Arc::new(client) })
    }
}

/// Lets everyone in who proves to have the key of their certificate. Whether we know that key is asked right after.
#[derive(Debug)]
struct Anyone(Arc<CryptoProvider>);

impl Anyone {
    fn proven(
        &self,
        text: &[u8],
        by: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(text, by, signed, &self.0.signature_verification_algorithms)
    }

    fn schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn old() -> Error {
    Error::General("only TLS 1.3".into())
}

impl ServerCertVerifier for Anyone {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(old())
    }

    fn verify_tls13_signature(
        &self,
        text: &[u8],
        by: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.proven(text, by, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

impl ClientCertVerifier for Anyone {
    fn root_hint_subjects(&self) -> &[Names] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(old())
    }

    fn verify_tls13_signature(
        &self,
        text: &[u8],
        by: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.proven(text, by, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}
