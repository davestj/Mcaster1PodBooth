// SPDX-License-Identifier: GPL-3.0-or-later
//! Backstage chat. The hostmaster keeps the log and numbers it. Co-hosts say which number they saw last, and keep what they
//! wrote until it comes back in the log, so nothing is lost or doubled when a connection breaks.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Whom messages are from and to when an AI sits with the hostmaster. No key of a PodBooth looks like this.
pub const AI: &str = "ai";
/// Letters in a message.
pub const LONGEST: usize = 1000;
/// Messages that are kept, until PodBooth is closed.
const MOST: usize = 1000;
/// Messages that wait for a connection.
const WAITING: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub number: u64,
    /// Given by whoever wrote it, to recognize it again.
    pub key: String,
    /// Key of the PodBooth it came from.
    pub from: String,
    pub name: String,
    /// Only for this one. `None`: for everyone.
    pub to: Option<String>,
    pub text: String,
    /// Seconds since 1970, by the clock of the hostmaster.
    pub time: i64,
}

impl Message {
    pub fn is_for(&self, id: &str) -> bool {
        self.from == id || self.to.as_ref().is_none_or(|to| to == id)
    }
}

/// Written here, and not yet in the log.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub key: String,
    pub to: Option<String>,
    pub text: String,
}

/// Somebody one can write to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Member {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct Chat {
    /// Which log this is. A hostmaster that was started again has a new one.
    pub log: String,
    pub last: u64,
    pub messages: Vec<Message>,
    pub drafts: Vec<Draft>,
    pub people: Vec<Member>,
}

pub fn tidy(text: &str) -> String {
    text.trim().chars().map(|c| if c == '\n' || c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).take(LONGEST).collect()
}

impl Chat {
    fn keep(&mut self, message: Message) {
        self.last = message.number;
        self.messages.push(message);
        if self.messages.len() > MOST {
            self.messages.remove(0);
        }
    }

    /// As the hostmaster: into the log, once.
    pub fn add(&mut self, key: &str, from: &str, name: &str, to: Option<String>, text: &str) {
        let text = tidy(text);
        if text.is_empty() || self.messages.iter().any(|m| m.key == key && m.from == from) {
            return;
        }
        let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64);
        let (key, from, name) = (key.chars().take(64).collect(), from.to_owned(), name.to_owned());
        self.keep(Message { number: self.last + 1, key, from, name, to, text, time });
    }

    /// As a co-host: written here, until the log has it.
    pub fn write(&mut self, draft: Draft) {
        if !draft.text.is_empty() && self.drafts.len() < WAITING {
            self.drafts.push(draft);
        }
    }

    /// As a co-host: this is the log that counts from here on.
    pub fn follow(&mut self, log: String) {
        if self.log != log {
            (self.log, self.last) = (log, 0);
        }
    }

    /// As a co-host: from the log.
    pub fn take(&mut self, mut message: Message, me: &str) {
        if message.from == me {
            self.drafts.retain(|d| d.key != message.key);
        }
        if message.number > self.last {
            (message.name, message.text) = (crate::tidy(&message.name), tidy(&message.text));
            // A new log begins at one, but may hold what we have seen in the old one.
            self.keep(message);
        }
    }

    /// What somebody hasn't seen yet.
    pub fn after(&self, number: u64, id: &str) -> Vec<Message> {
        self.messages.iter().filter(|m| m.number > number && m.is_for(id)).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_doubled_and_private_stays_private() {
        let mut log = Chat { log: "one".into(), ..Chat::default() };
        log.add("k1", "a", "Alex", None, "Hello\nall");
        log.add("k1", "a", "Alex", None, "Hello\nall");
        log.add("k2", "a", "Alex", Some("b".into()), "Only you");
        log.add("k3", "a", "Alex", None, " \u{7} ");
        assert_eq!(
            log.messages.iter().map(|m| (m.number, m.text.as_str())).collect::<Vec<_>>(),
            [(1, "Hello all"), (2, "Only you")]
        );
        let seen = |id| log.after(0, id).len();
        assert_eq!((seen("a"), seen("b"), seen("c"), log.after(1, "c").len()), (2, 2, 1, 0));

        let mut mine = Chat::default();
        mine.write(Draft { key: "k1".into(), to: None, text: "Hello all".into() });
        mine.follow("one".into());
        for _ in 0..2 {
            log.after(0, "a").into_iter().for_each(|m| mine.take(m, "a"));
        }
        assert_eq!((mine.messages.len(), mine.drafts.len(), mine.last), (2, 0, 2));
        mine.follow("two".into());
        assert_eq!(mine.last, 0);
    }
}
