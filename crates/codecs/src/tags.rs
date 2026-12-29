// SPDX-License-Identifier: GPL-3.0-or-later
//! What players show: ID3 version 2.3, which every one of them reads.

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub author: String,
    pub show: String,
    pub number: u32,
    pub year: i16,
    pub notes: String,
    /// A JPEG.
    pub cover: Vec<u8>,
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    /// Seconds in the finished file.
    pub from: f64,
    pub to: f64,
    pub name: String,
}

fn frame(id: &str, body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u32).to_be_bytes();
    [id.as_bytes(), &size, &[0, 0], body].concat()
}

/// UTF-16, as version 2.3 has no UTF-8.
fn wide(text: &str) -> Vec<u8> {
    [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()
}

fn text(id: &str, text: &str) -> Vec<u8> {
    if text.trim().is_empty() { Vec::new() } else { frame(id, &[&[1][..], &wide(text.trim())].concat()) }
}

impl Tags {
    /// The beginning of the file, before the sound. Empty if there is nothing to say.
    pub fn bytes(&self) -> Vec<u8> {
        let mut all = Vec::new();
        all.extend(text("TIT2", &self.title));
        all.extend(text("TPE1", &self.author));
        all.extend(text("TALB", &self.show));
        if self.number > 0 {
            all.extend(text("TRCK", &self.number.to_string()));
        }
        if self.year > 0 {
            all.extend(text("TYER", &self.year.to_string()));
        }
        if all.is_empty() {
            return all;
        }
        all.extend(text("TCON", "Podcast"));
        if !self.notes.trim().is_empty() {
            all.extend(frame("COMM", &[&b"\x01eng"[..], &wide(""), &[0, 0], &wide(self.notes.trim())].concat()));
        }
        if !self.cover.is_empty() {
            all.extend(frame("APIC", &[&b"\0image/jpeg\0\x03\0"[..], &self.cover].concat()));
        }
        // The table of contents counts them in one byte.
        let chapters = &self.chapters[..self.chapters.len().min(255)];
        if !chapters.is_empty() {
            let names: Vec<String> = (0..chapters.len()).map(|i| format!("chp{i}\0")).collect();
            all.extend(frame("CTOC", &[&b"toc\0\x03"[..], &[chapters.len() as u8], names.concat().as_bytes()].concat()));
            for (chapter, id) in chapters.iter().zip(&names) {
                let ms = |s: f64| ((s * 1000.0).round() as u32).to_be_bytes();
                let body = [id.as_bytes(), &ms(chapter.from), &ms(chapter.to), &[0xff; 8], &text("TIT2", &chapter.name)];
                all.extend(frame("CHAP", &body.concat()));
            }
        }
        // Its size has seven bits in each byte.
        let size = [21, 14, 7, 0].map(|by| (all.len() >> by & 0x7f) as u8);
        [&b"ID3\x03\0\0"[..], &size, &all].concat()
    }
}
