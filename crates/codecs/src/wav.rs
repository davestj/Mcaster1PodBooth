// SPDX-License-Identifier: GPL-3.0-or-later
// From Mcaster1MovieMate, commit 9b7f3ff.
//! Crash-safe 24-bit WAV writer.
//!
//! The header is rewritten about once a second, so a take interrupted by a crash or power cut is
//! still a valid file. Space for an RF64 `ds64` chunk is reserved up front, and the file switches
//! to RF64 once it passes the 4 GB limit of plain WAV.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// RIFF id + size + WAVE, a 28-byte ds64/JUNK body, a 40-byte extensible fmt body, data header.
pub(crate) const HEADER_LEN: u64 = 12 + (8 + 28) + (8 + 40) + 8;
const BYTES_PER_SAMPLE: u64 = 3;

pub struct TakeWriter {
    out: BufWriter<File>,
    channels: u16,
    rate: u32,
    data_bytes: u64,
    synced_bytes: u64,
}

impl TakeWriter {
    /// Fails if `path` already exists: a take is never overwritten.
    pub fn create(path: &Path, channels: u16, rate: u32) -> io::Result<Self> {
        let mut file = File::options().write(true).create_new(true).open(path)?;
        file.write_all(&header(channels, rate, 0))?;
        Ok(Self { out: BufWriter::with_capacity(1 << 20, file), channels, rate, data_bytes: 0, synced_bytes: 0 })
    }

    /// Append interleaved samples held as 24-bit values in the low bits of an `i32`.
    pub fn write(&mut self, samples: &[i32]) -> io::Result<()> {
        for s in samples {
            self.out.write_all(&s.to_le_bytes()[..3])?;
        }
        self.data_bytes += samples.len() as u64 * BYTES_PER_SAMPLE;
        let per_second = self.rate as u64 * self.channels as u64 * BYTES_PER_SAMPLE;
        if self.data_bytes - self.synced_bytes >= per_second {
            self.sync_header()?;
        }
        Ok(())
    }

    pub fn frames(&self) -> u64 {
        self.data_bytes / (self.channels as u64 * BYTES_PER_SAMPLE)
    }

    fn sync_header(&mut self) -> io::Result<()> {
        self.out.flush()?;
        let end = HEADER_LEN + self.data_bytes;
        let file = self.out.get_mut();
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header(self.channels, self.rate, self.data_bytes))?;
        file.seek(SeekFrom::Start(end))?;
        self.synced_bytes = self.data_bytes;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<u64> {
        if self.data_bytes % 2 == 1 {
            self.out.write_all(&[0])?; // RIFF chunks are padded to an even length
        }
        self.sync_header()?;
        self.out.get_ref().sync_all()?;
        Ok(self.frames())
    }
}

/// Reads what [`TakeWriter`] wrote, also when it was never finished.
pub struct TakeReader {
    file: BufReader<File>,
    pub channels: u16,
    pub rate: u32,
    pub frames: u64,
    at: u64,
    bytes: Vec<u8>,
}

impl TakeReader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {what}", path.display()));
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        let mut head = [0; HEADER_LEN as usize];
        file.read_exact(&mut head).map_err(|_| bad("the file is too short"))?;
        let (channels, rate) =
            (u16::from_le_bytes([head[58], head[59]]), u32::from_le_bytes([head[60], head[61], head[62], head[63]]));
        if channels == 0 || rate == 0 || head != header(channels, rate, data_length(&head))[..] {
            return Err(bad("not a recording of PodBooth"));
        }
        // The length in the file, not the one in the header: after a crash there can be more.
        let frames = (length - HEADER_LEN) / (u64::from(channels) * BYTES_PER_SAMPLE);
        Ok(Self { file: BufReader::with_capacity(1 << 18, file), channels, rate, frames, at: 0, bytes: Vec::new() })
    }

    pub fn seek(&mut self, frame: u64) -> io::Result<()> {
        self.at = frame.min(self.frames);
        self.file.seek(SeekFrom::Start(HEADER_LEN + self.at * u64::from(self.channels) * BYTES_PER_SAMPLE))?;
        Ok(())
    }

    /// Adds up to `frames` interleaved frames to `out` and returns how many.
    pub fn read(&mut self, frames: usize, out: &mut Vec<f32>) -> io::Result<usize> {
        let frames = (self.frames - self.at).min(frames as u64);
        self.bytes.resize(frames as usize * usize::from(self.channels) * BYTES_PER_SAMPLE as usize, 0);
        self.file.read_exact(&mut self.bytes)?;
        self.at += frames;
        out.extend(
            self.bytes.as_chunks::<3>().0.iter().map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0),
        );
        Ok(frames as usize)
    }
}

fn data_length(head: &[u8]) -> u64 {
    let word = |at: usize| u64::from(u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]));
    if &head[..4] == b"RF64" { word(28) | word(32) << 32 } else { word(HEADER_LEN as usize - 4) }
}

fn header(channels: u16, rate: u32, data: u64) -> Vec<u8> {
    let riff = HEADER_LEN - 8 + data + data % 2;
    let rf64 = riff > u32::MAX as u64;
    let block = channels * BYTES_PER_SAMPLE as u16;
    let size32 = |v: u64| if rf64 { u32::MAX } else { v as u32 }.to_le_bytes();
    let mut h = Vec::with_capacity(HEADER_LEN as usize);
    h.extend(if rf64 { b"RF64" } else { b"RIFF" });
    h.extend(size32(riff));
    h.extend(b"WAVE");
    h.extend(if rf64 { b"ds64" } else { b"JUNK" });
    h.extend(28u32.to_le_bytes());
    if rf64 {
        h.extend(riff.to_le_bytes());
        h.extend(data.to_le_bytes());
        h.extend((data / block as u64).to_le_bytes());
        h.extend(0u32.to_le_bytes());
    } else {
        h.extend([0; 28]);
    }
    h.extend(b"fmt ");
    h.extend(40u32.to_le_bytes());
    h.extend(0xFFFEu16.to_le_bytes()); // WAVE_FORMAT_EXTENSIBLE, required for 24-bit
    h.extend(channels.to_le_bytes());
    h.extend(rate.to_le_bytes());
    h.extend((rate * block as u32).to_le_bytes());
    h.extend(block.to_le_bytes());
    h.extend(24u16.to_le_bytes());
    h.extend(22u16.to_le_bytes());
    h.extend(24u16.to_le_bytes());
    let mask: u32 = match channels {
        1 => 4,
        2 => 3,
        _ => 0,
    };
    h.extend(mask.to_le_bytes());
    // KSDATAFORMAT_SUBTYPE_PCM
    h.extend([1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    h.extend(b"data");
    h.extend(size32(data));
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("podbooth-{}-{name}.wav", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn header_length_and_sizes() {
        let h = header(2, 192_000, 600);
        assert_eq!(h.len() as u64, HEADER_LEN);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64, HEADER_LEN - 8 + 600);
        assert_eq!(&h[h.len() - 4..], &600u32.to_le_bytes());
    }

    #[test]
    fn switches_to_rf64_past_4gb() {
        let data = 5_000_000_004;
        let h = header(2, 192_000, data);
        assert_eq!(&h[0..4], b"RF64");
        assert_eq!(&h[12..16], b"ds64");
        assert_eq!(u64::from_le_bytes(h[28..36].try_into().unwrap()), data);
        assert_eq!(&h[h.len() - 4..], &u32::MAX.to_le_bytes());
    }

    #[test]
    fn unfinished_take_is_still_readable() {
        let p = temp("crash");
        let mut w = TakeWriter::create(&p, 1, 1000).unwrap();
        w.write(&vec![-8_388_608; 1500]).unwrap();
        std::mem::forget(w); // simulate a crash: no finish(), no flush on drop
        let bytes = std::fs::read(&p).unwrap();
        let at = HEADER_LEN as usize;
        let len = u32::from_le_bytes(bytes[at - 4..at].try_into().unwrap()) as usize;
        assert_eq!(len, 4500);
        assert_eq!(bytes.len(), at + len);
        assert_eq!(&bytes[at..at + 3], &[0, 0, 0x80]);
        let (mut r, mut sound) = (TakeReader::open(&p).unwrap(), Vec::new());
        assert_eq!((r.rate, r.channels, r.frames), (1000, 1, 1500));
        r.seek(1000).unwrap();
        assert_eq!(r.read(9999, &mut sound).unwrap(), 500);
        assert_eq!(sound[0], -1.0);
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn never_overwrites() {
        let p = temp("exists");
        TakeWriter::create(&p, 1, 1000).unwrap().finish().unwrap();
        assert!(TakeWriter::create(&p, 1, 1000).is_err());
        std::fs::remove_file(p).unwrap();
    }
}
