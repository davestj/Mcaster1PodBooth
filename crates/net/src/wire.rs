// SPDX-License-Identifier: GPL-3.0-or-later
//! What booths say to each other: a length, then JSON.

use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::chat::{Member, Message};
use crate::{Desk, Ready, Role};

/// Rises when older booths would misunderstand us. New words alone don't need that, they are skipped.
pub const PROTOCOL: u32 = 1;
/// Who isn't known yet has little to say.
const STRANGER: usize = 4 << 10;
const FRIEND: usize = 4 << 20;
const DATA: u32 = 1 << 31;
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "lowercase")]
pub enum Word {
    Hello {
        protocol: u32,
        name: String,
        role: Role,
        known: bool,
        pair: bool,
        /// Only to fetch recordings, beside the connection that is there.
        #[serde(default)]
        carry: bool,
    },
    /// Fingerprint of our secret, so that nobody can pick theirs to fit ours.
    Commit {
        hash: String,
    },
    Nonce {
        nonce: String,
    },
    /// Both numbers are the same, says the person.
    Yes,
    No {
        why: String,
    },
    Desk(Desk),
    /// Seconds into the script, and whether it rolls.
    Roll {
        at: f64,
        run: bool,
    },
    /// You have no part in the show at the moment.
    Free,
    /// Voices can go now, with these keys: theirs, as the hostmaster uses them, and yours.
    Voice {
        session: u32,
        ours: String,
        yours: String,
    },
    /// Where we hear them.
    VoiceAt {
        port: u16,
    },
    VoiceEnd,
    Alive,
    /// What time is it there? With ours, to recognize the answer.
    Ask {
        at: f64,
    },
    Time {
        at: f64,
        here: f64,
    },
    Ready(Ready),
    /// A recording, from a byte on. The answer is its size, and then the bytes.
    Want {
        recording: String,
        file: String,
        from: u64,
    },
    Sending {
        size: u64,
    },
    /// Not as text: the first bit of the length marks it.
    #[serde(skip)]
    Data(Vec<u8>),
    /// The log of the chat that the hostmaster keeps.
    Log {
        log: String,
    },
    /// The last message that a co-host saw, and of which log.
    Seen {
        log: String,
        number: u64,
    },
    Chat(Message),
    /// A co-host wrote something.
    Say {
        key: String,
        to: Option<String>,
        text: String,
    },
    People {
        people: Vec<Member>,
    },
    /// What was written can't go there, as they left.
    Nobody {
        key: String,
    },
    #[serde(other)]
    Other,
}

pub struct Line {
    pub words: mpsc::Receiver<Word>,
    out: Box<dyn AsyncWrite + Send + Unpin>,
    reader: JoinHandle<()>,
    friend: tokio::sync::watch::Sender<bool>,
}

impl Line {
    pub fn new(stream: impl AsyncRead + AsyncWrite + Send + 'static) -> Self {
        let (mut input, out) = tokio::io::split(stream);
        let (tx, words) = mpsc::channel(32);
        let (friend, known) = tokio::sync::watch::channel(false);
        // On its own, because reading half a message must not be broken off.
        let reader = tokio::spawn(async move {
            while let Ok(word) = read(&mut input, || if *known.borrow() { FRIEND } else { STRANGER }).await {
                if tx.send(word).await.is_err() {
                    break;
                }
            }
        });
        Self { words, out: Box::new(out), reader, friend }
    }

    pub fn befriend(&self) {
        self.friend.send_replace(true);
    }

    pub async fn say(&mut self, word: &Word) -> Result<()> {
        let text = if let Word::Data(_) = word { Vec::new() } else { serde_json::to_vec(word)? };
        let (bytes, mark) = if let Word::Data(data) = word { (data, DATA) } else { (&text, 0) };
        ensure!(bytes.len() <= FRIEND, "the script is too long to send");
        let mut all = (u32::try_from(bytes.len())? | mark).to_be_bytes().to_vec();
        all.extend(bytes);
        let send = async {
            self.out.write_all(&all).await?;
            self.out.flush().await
        };
        Ok(timeout(PATIENCE, send).await.context("no answer")??)
    }

    pub async fn hear(&mut self, patience: Duration) -> Result<Word> {
        timeout(patience, self.words.recv()).await.context("no answer")?.context("the connection was closed")
    }

    /// Says why, and waits until it is out.
    pub async fn refuse(&mut self, why: &str) {
        let _ = self.say(&Word::No { why: why.to_owned() }).await;
        self.part().await;
    }

    /// Ends the connection, but not before the other side has read everything: with something of theirs unread, Windows would
    /// throw away our last words.
    pub async fn part(&mut self) {
        let wait = async {
            let _ = self.out.shutdown().await;
            while self.words.recv().await.is_some() {}
        };
        let _ = timeout(Duration::from_secs(1), wait).await;
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

async fn read(input: &mut (impl AsyncRead + Unpin), most: impl Fn() -> usize) -> Result<Word> {
    let length = input.read_u32().await?;
    let (length, data) = ((length & !DATA) as usize, length & DATA != 0);
    ensure!(length <= most(), "too long");
    let mut text = vec![0; length];
    input.read_exact(&mut text).await?;
    if data {
        return Ok(Word::Data(text));
    }
    Ok(serde_json::from_slice(&text)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_later_versions_are_skipped() {
        let read = |text: &str| serde_json::from_str::<Word>(text).unwrap();
        assert_eq!(read(r#"{"is":"applause","loud":true}"#), Word::Other);
        assert_eq!(read(r#"{"is":"roll","at":2.5,"run":true,"new":1}"#), Word::Roll { at: 2.5, run: true });
        let desk = Word::Desk(Desk { person: "Alex".into(), script: Some("Hello".into()), ..Desk::default() });
        assert_eq!(read(&serde_json::to_string(&desk).unwrap()), desk);
    }

    #[tokio::test]
    async fn strangers_have_to_be_brief() {
        let long = Word::No { why: "x".repeat(STRANGER) };
        for (friend, arrives) in [(false, false), (true, true)] {
            let (a, b) = tokio::io::duplex(1 << 20);
            let (mut a, mut b) = (Line::new(a), Line::new(b));
            if friend {
                b.befriend();
            }
            a.say(&long).await.unwrap();
            assert_eq!(b.hear(Duration::from_secs(2)).await.is_ok(), arrives);
        }
    }
}
