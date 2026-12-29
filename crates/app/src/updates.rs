// SPDX-License-Identifier: GPL-3.0-or-later
//! Asks mcaster1.com for the newest version, only when the user wants to know. It sends nothing
//! about the user or this computer, and never downloads or installs anything by itself.

use std::cmp::Ordering;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PAGE: &str = "https://mcaster1.com/mcaster1podbooth/";
const API: &str = "https://mcaster1.com/api/updates.php?app=mcaster1podbooth";

#[derive(Deserialize)]
struct Answer {
    latest: Latest,
}

#[derive(Deserialize)]
struct Latest {
    version: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    release_notes: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub notes: String,
    pub newer: bool,
}

/// 0.1.9 comes before 0.1.10, and 1.0.0-beta before 1.0.0.
fn compare(a: &str, b: &str) -> Option<Ordering> {
    let parse = |text: &str| {
        let (numbers, rest) = text.split_once('-').unwrap_or((text, ""));
        let numbers: Vec<u32> = numbers.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        (numbers.len() == 3).then(|| (numbers, rest.is_empty(), rest.to_owned()))
    };
    Some(parse(a)?.cmp(&parse(b)?))
}

/// Text from the network, without anything that could break the layout.
fn tidy(text: &str, most: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(most).collect()
}

fn read(status: u16, body: &str) -> Result<Release> {
    match status {
        200 => {}
        404 => bail!("no version of PodBooth is listed there yet"),
        _ => bail!("mcaster1.com answered with code {status}"),
    }
    let latest = serde_json::from_str::<Answer>(body).context("the answer of mcaster1.com can't be read")?.latest;
    let order = compare(&latest.version, VERSION).context("the answer of mcaster1.com has no version")?;
    Ok(Release {
        version: tidy(&latest.version, 30),
        date: tidy(&latest.date, 20),
        notes: tidy(&latest.release_notes, 600),
        newer: order == Ordering::Greater,
    })
}

pub fn ask() -> Result<Release> {
    let (status, body) = podbooth_publish::get(API).context("mcaster1.com can't be reached")?;
    read(status, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_in_order() {
        for (a, b) in [("0.1.9", "0.1.10"), ("1.0.0-beta", "1.0.0"), ("0.9.0-alpha", "0.9.0-beta"), ("0.9.9", "1.0.0-alpha")] {
            assert_eq!(compare(a, b), Some(Ordering::Less), "{a} {b}");
        }
        assert_eq!(compare("1.0", "1.0.0"), None);
    }

    #[test]
    fn answers_are_read_with_care() {
        let answer = |version: &str| {
            format!(r#"{{"api":1,"latest":{{"version":"{version}","date":"2026-12-29","release_notes":"New\u0007s"}}}}"#)
        };
        let found = read(200, &answer("99.0.0")).unwrap();
        assert!(found.newer && found.notes == "News");
        assert!(!read(200, &answer(VERSION)).unwrap().newer);
        assert!(!read(200, &answer("0.0.1")).unwrap().newer);
        for (status, body) in [(200, "<html>"), (200, &*answer("soon")), (404, "{}"), (503, "{}")] {
            assert!(read(status, body).is_err(), "{status} {body}");
        }
    }
}
