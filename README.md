<div align="center">

<img src="crates/app/assets/app.png" width="128" alt="Mcaster1PodBooth icon">

# Mcaster1PodBooth

**A studio for podcasts and video podcasts in one app: record, edit, publish. For macOS, Windows and Linux. Written in Rust.**

[![Version](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Fdavestj%2FMcaster1PodBooth%2Fmain%2FCargo.toml&query=workspace.package.version&label=version&color=0ea5e9)](CHANGELOG.md)
[![macOS](https://github.com/davestj/Mcaster1PodBooth/actions/workflows/macos.yml/badge.svg?branch=main)](https://github.com/davestj/Mcaster1PodBooth/actions/workflows/macos.yml)
[![Windows](https://github.com/davestj/Mcaster1PodBooth/actions/workflows/windows.yml/badge.svg?branch=main)](https://github.com/davestj/Mcaster1PodBooth/actions/workflows/windows.yml)
[![Linux](https://github.com/davestj/Mcaster1PodBooth/actions/workflows/linux.yml/badge.svg?branch=main)](https://github.com/davestj/Mcaster1PodBooth/actions/workflows/linux.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-1565c0)](LICENSE)

![Podcast studio](https://img.shields.io/badge/app-podcast%20studio-ffc42e)
![macOS](https://img.shields.io/badge/macOS-13%2B-0d2342?logo=apple&logoColor=white)
![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011%20%28early%20test%29-0d2342)
![Linux](https://img.shields.io/badge/Linux-Ubuntu%20%7C%20Debian%20%28early%20test%29-0d2342?logo=linux&logoColor=white)
![Rust 1.95+](https://img.shields.io/badge/Rust-1.95%2B-0d2342?logo=rust&logoColor=white)
![Sound](https://img.shields.io/badge/sound-24--bit%20%7C%20stereo%20MP3%20%7C%20--16%20LUFS-0d2342)
![Video](https://img.shields.io/badge/video-1080p%20MP4%20%28macOS%29-0d2342)
![Publishing](https://img.shields.io/badge/publishing-HTTPS%20%7C%20SFTP%20%7C%20SCP-0d2342?logo=rss&logoColor=white)

[Website](https://mcaster1.com/mcaster1podbooth/) ·
[What's new](CHANGELOG.md) ·
[Plan](docs/PLAN.md) ·
[Report a problem](https://github.com/davestj/Mcaster1PodBooth/issues)

<img src="docs/images/record.jpg" width="900" alt="Recording: a 3D microphone in the booth, the clock, and a level for each microphone">
<img src="docs/images/edit.jpg" width="900" alt="Editing: three cameras, who is on screen when, and a waveform with chapters for each voice">

</div>

**An early version, in development.** macOS is the only system tried by hand so far; Windows and Linux are tested by GitHub on
every push. Keep copies of recordings that matter.

## What it does

| | |
|---|---|
| **Plan** | Shows and episodes with notes and a cover picture, and the show's own music and sounds |
| **Record** | A 24-bit file for each microphone, or a mixer as a stereo track; hear yourself; markers; a take survives a crash |
| **Cameras** | Several at once on the Mac, an iPhone included, each in a file of its own, in step with the sound |
| **Teleprompter** | For up to eight people: on a monitor, a TV over AirPlay, or any phone, tablet or browser by scanning a code |
| **PodCasterNet** | Several PodBooths in one show: the hostmaster finds the others on the Wi-Fi, and everyone reads their own script on their own computer, with a chat backstage and cues such as "wrap up". A rundown with a show clock tells everyone when they are on or next, and breaking news slides into the scripts. One press records everyone at home in full quality, and the recordings come to the hostmaster, lined up. Everyone hears each other live, the hostmaster can say a word into one ear, and there is a cough button. Growing step by step, see the [plan](docs/PODCASTERNET.md) |
| **AI co-host** | A model in Ollama on your own computer sits in the show, knows the script and the rundown, and answers in the chat backstage. Always labeled as an AI, for your co-hosts and for your listeners. It writes for now, and gets a voice next |
| **Soundboard** | Jingles on F1 to F12 while you record; they stay separate from the voices, so they can still be moved out |
| **Edit** | Cut, trim, bring back, undo and zoom; your recordings are never changed |
| **Video** | Choose who is seen, or let PodBooth follow who talks; up to four people side by side; names on screen; MP4 in 1080p |
| **Voices** | Volume, place from left to right, noise removal, even loudness and less rumble, for each microphone |
| **Music** | Intro, outro and background from MP3, M4A, WAV, AIFF, FLAC or OGG, which go down by themselves while someone talks |
| **Finish** | Stereo MP3 at -16 LUFS with title, notes, cover and chapters inside |
| **Publish** | One click makes and sends the episode, a smaller video for the web, the cover and the RSS feed, by HTTPS PUT, SFTP or SCP; always encrypted; goes on after a broken connection; passwords stay in the system's keychain |
| **Web server** | Built in, with an admin area in the browser and a guide for nginx and Let's Encrypt |

## Get it

| System | File | Needs |
|---|---|---|
| macOS | `.dmg` or `.pkg`, signed and notarized | macOS 13 or later, Apple silicon or Intel |
| Windows | setup program, signed; an early test | Windows 10 or 11, 64-bit |
| Debian, Ubuntu | `.deb`, signed; an early test | Debian 13 or Ubuntu 24.04, or later; 64-bit Intel/AMD |

All are on [mcaster1.com/mcaster1podbooth](https://mcaster1.com/mcaster1podbooth/) as soon as they are ready. In the app, **Preferences > About > Check for
updates** tells whether there is a newer version.

## Build and run

This needs Rust 1.95+. On Linux, also `libasound2-dev` and `pkg-config`; on macOS and Windows, nothing else.

```bash
cargo run --release                 # the app
cargo run --release -- --help       # rooms, inputs and screenshots from the command line
cargo test --workspace              # needs no sound device; the server tests need OpenSSH and openssl
cargo xtask policy                  # fails if anything but Rust gets in
cargo xtask app                     # Mcaster1PodBooth.app in dist/, for this Mac only
```

## 100% Rust

The app, its sound engine, MP3 encoder, 3D scene, server connections and tools are Rust. `ring`, for encryption, is the one
library that contains anything else; besides it there are only the operating system's own interfaces. `cargo xtask policy` checks
that.

## Layout

| Crate | Job |
|---|---|
| `podbooth-core` | Shows, episodes, takes and cuts, and saving them |
| `podbooth-dsp` | Noise removal, even loudness, less rumble, music below voices |
| `podbooth-codecs` | Recordings, mixing, music files, MP3 with tags and chapters |
| `podbooth-audio` | Sound devices: recording, playing, hearing yourself |
| `podbooth-camera` | Cameras, films and the finished video (macOS so far) |
| `podbooth-publish` | RSS feed, HTTPS, SFTP, SCP |
| `podbooth-web` | The web server, its admin area and the guide for nginx |
| `podbooth-voice` | Live voice: compression, late and lost packets, and everyone's own mix |
| `podbooth-ai` | Talks to Ollama for the AI co-host |
| `podbooth-net` | PodCasterNet: finding, pairing and the connections between PodBooths |
| `podbooth-scene` | The 3D booth and icons |
| `podbooth-app` | The window |
| `xtask` | Policy check, icons, packages |

More in [docs](docs): [requirements](docs/REQUIREMENTS.md), [design](docs/DESIGN.md), [scope](docs/SCOPE.md), [plan](docs/PLAN.md), [PodCasterNet](docs/PODCASTERNET.md).

Branding follows the MediaCast One press page: https://mediacast.one/press.php

Copyright (C) 2026 David St. John. Licensed under GPL-3.0-or-later; see [LICENSE](LICENSE).
