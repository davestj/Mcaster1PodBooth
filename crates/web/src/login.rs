// SPDX-License-Identifier: GPL-3.0-or-later
//! The password of the admin area, and who has entered it.

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as TEXT;
use ring::{digest, pbkdf2, rand};

/// What OWASP recommends for this way.
const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();
const WAY: pbkdf2::Algorithm = pbkdf2::PBKDF2_HMAC_SHA256;
const LASTS: Duration = Duration::from_secs(12 * 3600);
/// Wrong passwords before everyone has to wait.
const TRIES: u32 = 5;
const WAIT: Duration = Duration::from_secs(60);

pub fn random<const N: usize>() -> Result<[u8; N]> {
    Ok(rand::generate(&rand::SystemRandom::new()).map_err(|_| anyhow!("the system gives no random numbers"))?.expose())
}

pub fn token() -> Result<String> {
    Ok(TEXT.encode(random::<32>()?))
}

pub fn hash(password: &str) -> Result<String> {
    let salt = random::<16>()?;
    let mut out = [0; 32];
    pbkdf2::derive(WAY, ROUNDS, &salt, password.as_bytes(), &mut out);
    Ok(format!("{ROUNDS}.{}.{}", TEXT.encode(salt), TEXT.encode(out)))
}

pub fn right(password: &str, hash: &str) -> bool {
    let mut parts = hash.split('.');
    let mut next = || parts.next().unwrap_or_default();
    let (rounds, salt, good) = (next().parse().ok().and_then(NonZeroU32::new), TEXT.decode(next()), TEXT.decode(next()));
    let (Some(rounds), Ok(salt), Ok(good)) = (rounds, salt, good) else { return false };
    pbkdf2::verify(WAY, rounds, &salt, password.as_bytes(), &good).is_ok()
}

struct Session {
    /// Only its hash, so that nobody finds a token by comparing times.
    token: Vec<u8>,
    /// In every form, so that other sites can't send one.
    form: String,
    until: Instant,
}

#[derive(Default)]
pub struct Sessions {
    open: Vec<Session>,
    wrong: u32,
    last: Option<Instant>,
}

fn mark(token: &str) -> Vec<u8> {
    digest::digest(&digest::SHA256, token.as_bytes()).as_ref().to_vec()
}

impl Sessions {
    pub fn waiting(&mut self) -> bool {
        if self.last.is_some_and(|l| l.elapsed() > WAIT) {
            (self.wrong, self.last) = (0, None);
        }
        self.wrong >= TRIES
    }

    pub fn refused(&mut self) {
        self.wrong += 1;
        self.last = Some(Instant::now());
    }

    pub fn begin(&mut self) -> Result<String> {
        let (token, form) = (token()?, token()?);
        (self.wrong, self.last) = (0, None);
        self.open.retain(|s| s.until > Instant::now());
        self.open.push(Session { token: mark(&token), form, until: Instant::now() + LASTS });
        Ok(token)
    }

    /// What its forms have to carry.
    pub fn form(&self, token: &str) -> Option<String> {
        let mark = mark(token);
        self.open.iter().find(|s| s.token == mark && s.until > Instant::now()).map(|s| s.form.clone())
    }

    pub fn end(&mut self, token: &str) {
        let mark = mark(token);
        self.open.retain(|s| s.token != mark);
    }
}
