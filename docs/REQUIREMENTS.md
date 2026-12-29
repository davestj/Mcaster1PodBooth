# Requirements

## 100% Rust (Dave, 2026-12-29)

| Area | Requirement |
|---|---|
| Version | Rust 1.95 or newer, edition 2024, same as the other Mcaster1 Rust apps |
| Our code | All of it: app, sound engine, command line, server, guest page, build and release tools |
| Libraries | Rust only. No C or C++ libraries, linked in or loaded at run time. No FFmpeg, LAME, libopus, fdk-aac or SQLite |
| Guest web page | Rust compiled to WebAssembly. The HTML and CSS it needs, and the JavaScript that the tools generate, are allowed |
| Build and release | `cargo xtask`, in Rust. No shell, Python or Makefile scripts |
| Unsafe code | Denied. Only crates that talk to the operating system may use it, each block with a `SAFETY` comment |
| Errors | No `unwrap` or `expect` outside tests |

### Allowed, because it cannot be Rust

1. **The operating system's own interfaces:** CoreAudio, WASAPI, ALSA, keychain, windows, graphics driver. Also
   Apple's and Microsoft's signing tools, which `xtask` starts.
2. **Plugins that the user installs:** VST3 and Audio Units, in a process of their own.
3. **Shaders in WGSL:** the small programs that draw 3D on the graphics card. Started from Rust through `wgpu`.
4. **Tools for checking results:** `ffprobe` and `ffmpeg` in tests. Never shipped.

### The one exception

**`ring`, for encryption** (HTTPS and SSH). Approved by Dave on 2026-12-29. It contains C and assembly. The core in pure
Rust, `rustls-rustcrypto`, is a pre-release; we change to it once it is stable. `ring` has no post-quantum key exchange,
which is why `rustls` calls it deprecated. `aws-lc-rs`, the usual choice of `ureq` and `russh`, stays out.

`cargo xtask policy` reads the full list of dependencies for macOS, Windows and Linux, and fails on anything that builds or
links C, apart from this exception and the system's own interfaces.

## Libraries to try first

Versions were looked up on crates.io on 2026-12-29. In use and tested: `eframe`, `cpal`, `rtrb`, `rusty_mp3`, `ebur128`,
`ureq`, `russh`, `russh-sftp`. `keyring` is in use, but saving a password was not tried yet. The rest is not tested.

| For | Library | Version |
|---|---|---|
| Window | `eframe` / `egui` on `wgpu` | 0.38, as in the sibling apps |
| Sound devices | `cpal`, `rtrb` | 0.18, 0.4, as in the sibling apps |
| Reading sound files | `symphonia` | 0.6.1 |
| MP3 encoding | `rusty_mp3`; second choice `shine-rs` | 1.8.1; 0.1.6 |
| AAC encoding | `oxideav-aac` or `rusty_aac` | 0.2.1; 2.3.1 |
| Opus, from phase 6 | `opus-pure` or `rusty-opus` | 0.2.7; 1.2.4 |
| Loudness | `ebur128` | 0.1.11 |
| Noise reduction | `nnnoiseless` | 0.5.2 |
| Transcripts | Whisper on `candle-transformers` | 0.11.1 |
| Tags | `lofty`; `id3` for chapters | 0.26; 1.17 |
| Feeds | `quick-xml` | 0.43 |
| Web requests | `ureq` with `rustls` | 3.6 |
| SFTP | `russh`, `russh-sftp` | 0.67; 4.0 |
| Keychain | `keyring` | 4.2 |
| Live guests | `str0m` or `webrtc` | 0.26; 0.21 |

The encoders are young. Each has to pass phase 0 before the app relies on it: its files play in Apple Podcasts, Spotify,
browsers and `ffprobe`, and a listening test against LAME finds no clear loss at 128 kbps stereo.
Check that licenses fit GPL-3.0-or-later. `ferrite-aac` comes from fdk-aac, whose license does not fit without an exception.

## Sound

- Records 24-bit WAV at 44.1 or 48 kHz, each microphone on a track of its own.
- A crash or power loss costs at most the last second.
- Loudness by ITU-R BS.1770. Target: -16 LUFS, always in stereo, peaks at most -1 dBTP.
- Recordings are never changed. Edits are a list of steps, saved separately.

## Publishing to servers (Dave, 2026-12-29)

- **HTTPS PUT, SFTP and SCP.** Always encrypted: there is no FTP and no plain HTTP upload.
- HTTPS signs in with user name and password, or with a token. It follows no redirect, so the login never reaches another server.
- SFTP and SCP sign in with a key file or a password. An unknown server gets nothing until the user has accepted its key.
- The feed goes last, so it never names a file that isn't there. An episode counts as published only when the server has
  confirmed both. Then PodBooth asks the public address, as a listener would, and says what it found.

## Files

- A show is a folder with readable files: `show.toml`, and for each episode a folder with `episode.toml`, tracks, transcript
  and exports. Easy to copy and back up, and it needs no database.
- Settings and shows are in the user's folders, never inside the signed app.

## Security and privacy

- Passwords and tokens are in the system keychain.
- SFTP checks the server's key. It asks the first time, and refuses when the key has changed.
- HTTPS certificates are always checked.
- Transcripts are made on the user's computer. Anything that sends sound or text elsewhere is off until turned on.

## Platforms

macOS 13 or later first, Apple silicon and Intel. Windows 10/11 and Debian/Ubuntu keep building from phase 1 and are
released after macOS.
