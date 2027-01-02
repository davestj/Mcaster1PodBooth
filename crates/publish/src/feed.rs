// SPDX-License-Identifier: GPL-3.0-or-later
use std::fmt::Write;

use podbooth_core::{Episode, ShowInfo};

use crate::{FEED, Server};

/// Text for XML. Characters that XML forbids are left out.
fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' => out.push(c),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

/// The feed that podcast apps read, with every published episode.
pub fn feed(show: &ShowInfo, episodes: &[Episode], server: &Server) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" \
         xmlns:itunes=\"http://www.itunes.com/dtds/podcast-1.0.dtd\" xmlns:atom=\"http://www.w3.org/2005/Atom\" \
         xmlns:podcast=\"https://podcastindex.org/namespace/1.0\">\n<channel>\n",
    );
    let mut line = |depth: usize, tag: &str, value: &str| {
        if !value.trim().is_empty() {
            let _ = writeln!(out, "{}<{tag}>{}</{tag}>", "  ".repeat(depth), text(value.trim()));
        }
    };
    let or = |a: &str, b: &str| if a.trim().is_empty() { b.to_owned() } else { a.to_owned() };
    let explicit = if show.explicit { "true" } else { "false" };
    line(1, "title", &show.title);
    line(1, "link", &or(&show.website, &server.public_url));
    line(1, "description", &or(&show.description, &show.title));
    line(1, "language", &or(&show.language, "en-us"));
    line(1, "itunes:author", &show.author);
    line(1, "itunes:explicit", explicit);
    line(1, "generator", "Mcaster1PodBooth");
    if !show.email.trim().is_empty() {
        let _ = writeln!(
            out,
            "  <itunes:owner><itunes:name>{}</itunes:name><itunes:email>{}</itunes:email></itunes:owner>",
            text(&show.author),
            text(&show.email)
        );
    }
    if !show.cover.is_empty() {
        let (url, title) = (text(&server.public(&show.cover)), text(&show.title));
        let link = text(&or(&show.website, &server.public_url));
        let _ = writeln!(out, "  <itunes:image href=\"{url}\"/>");
        let _ = writeln!(out, "  <image><url>{url}</url><title>{title}</title><link>{link}</link></image>");
    }
    let here = text(&server.public(FEED));
    let _ = writeln!(out, "  <atom:link href=\"{here}\" rel=\"self\" type=\"application/rss+xml\"/>");
    for episode in episodes {
        let info = &episode.info;
        let Some(done) = &info.published else { continue };
        let _ = writeln!(out, "  <item>\n    <title>{}</title>", text(&info.title));
        let _ = writeln!(out, "    <description>{}</description>", text(&or(&info.public_notes(), &info.title)));
        let _ = writeln!(out, "    <guid isPermaLink=\"false\">{}</guid>", text(&info.id));
        let _ = writeln!(out, "    <pubDate>{}</pubDate>", done.date.strftime("%a, %d %b %Y %H:%M:%S %z"));
        let url = text(&server.public(&done.file));
        let _ = writeln!(out, "    <enclosure url=\"{url}\" length=\"{}\" type=\"audio/mpeg\"/>", done.bytes);
        if let Some(video) = &done.video {
            // Apps that don't know this play the sound.
            let url = text(&server.public(&video.file));
            let _ =
                writeln!(out, "    <podcast:alternateEnclosure type=\"video/mp4\" length=\"{}\" height=\"720\">", video.bytes);
            let _ = writeln!(out, "      <podcast:source uri=\"{url}\"/>\n    </podcast:alternateEnclosure>");
        }
        let _ = writeln!(out, "    <itunes:duration>{}</itunes:duration>", done.seconds);
        let _ = writeln!(out, "    <itunes:episode>{}</itunes:episode>", info.number);
        let _ = writeln!(out, "    <itunes:explicit>{explicit}</itunes:explicit>\n  </item>");
    }
    out.push_str("</channel>\n</rss>\n");
    out
}
