# Mcaster1PodBooth

A podcast studio in one app: record, edit, publish. Written in Rust, macOS first, then Windows and Linux.

**State: 0.1.0-alpha.** Record every microphone of a sound device into its own file while you hear yourself, play jingles from
a soundboard, cut, clean up and place the voices, add music and chapters, make a stereo MP3 at podcast loudness, and publish
it with its feed by HTTPS PUT, SFTP or SCP.

```bash
cargo run --release                 # the app
cargo xtask app                     # Mcaster1PodBooth.app in dist/, for this Mac only
cargo test --workspace              # needs OpenSSH and openssl; no sound device
cargo xtask policy                  # fails if anything but Rust gets in
```

| Document | What it holds |
|---|---|
| [docs/REQUIREMENTS.md](docs/REQUIREMENTS.md) | Language, libraries, sound, security |
| [docs/DESIGN.md](docs/DESIGN.md) | Brand, screens, responsive layout |
| [docs/SCOPE.md](docs/SCOPE.md) | Features, and what comes from the older apps |
| [docs/PLAN.md](docs/PLAN.md) | Phases, exit tests, open decisions |

© 2026 David St. John. [GPL-3.0-or-later](LICENSE).
