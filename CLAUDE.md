# Mcaster1PodBooth

Standalone podcast studio in Rust. Read `docs/REQUIREMENTS.md`, `docs/DESIGN.md` and `docs/PLAN.md` first, and `docs/PODCASTERNET.md` for booths working together.

## Rules

- 100% Rust, as `docs/REQUIREMENTS.md` defines it. A new exception needs Dave's approval first.
- Commits and PRs have no Claude/Anthropic attribution. No backup files (`.bak`, `~`, `.orig`).
- Nothing is "done" without printed proof: `ffprobe` for sound files, a screenshot for screens, a real upload for publishing.
- The older apps are read-only references: `../Mcaster1Studio`, `../Mcaster1DSPEncoder` (podcast web studio: branch `origin/linux-dev`).
- The sound callback does not allocate, lock, log, do I/O or panic.
- Only the app crate depends on the GUI.
- Colors, sizes and spacing come from theme tokens, never from values in widget code.
- A control without an engine behind it is not shown. Nothing is reported as published until the other side confirms it.
- Every screen works at all three layout sizes before it counts as done.
- Passwords and tokens stay in the system keychain, and out of files, logs and `Debug`.
- Source files start with `// SPDX-License-Identifier: GPL-3.0-or-later`.
- Do not change network settings on any machine unless Dave asks.
- Mcaster1Studio2 and Mcaster1DSPEncoder2 keep their own podcast plans. Never change them from here.
- Commit and push every finished and tested round to `main` (Dave, 2026-12-29), without any attribution to an AI.

## Working on it

- No long tests and no builds with large files on Dave's Mac (Dave, 2027-01-01). Copy the tree to `mc1desktop`, folder
  `~/podbooth-build/source`, and run clippy and tests there, with `nice`. `podbooth-camera` has code that only the Mac uses, so leave it
  out of clippy on Linux. On the Mac only the installers, and delete `target` afterwards.
- `crates/app/src/place.rs` says where settings and shows are (Dave, 2027-01-01): never in music, documents or app data folders. macOS
  and Linux: shows in `~/PodcastShows/Mcaster1PodBooth`, settings in `~/etc/Mcaster1PodBooth`, those of a hostmaster in
  `/etc/Mcaster1PodBooth` (`crates/net/src/store.rs`). Windows: `Shows` and `Settings` beside the program. The installers make these places, the app makes what is missing. On Windows only `Shows` and `Settings` beside the program can be written
  by users, never the folder with the program.
- `crates/app/src/prefs.rs` is Preferences: what belongs to PodBooth itself. `--preferences sound` opens a page for a picture.

- `crates/app/src/state.rs` is everything the window shows and does, without drawing. `rooms.rs` draws the four rooms.
- Keep test runs away from real shows: `MC1PODBOOTH_DIR=/some/temp/dir`.
- A picture without a person: `mcaster1podbooth --room record --size 640x480 --screenshot out.png`. `--input NAME --record SECONDS` records.
- Test recording without a microphone: `--input "Loopback Audio"` while `say -a "Loopback Audio" "some words"` runs.
  Mcaster1AudioPipe does not carry sound back on Dave's Mac.
- `cargo run --release -p podbooth-audio --example probe` lists sound inputs.
- Icons and booth are in `crates/scene/src/*.wgsl`; after a change to the icons run `cargo xtask icons`.
- Cuts are seconds of the recording, in `Take::cuts`. `Mix` in `codecs` skips them, for playback and the MP3 alike.
- `cargo run --release -p podbooth-audio --example cuts` plays a recording with cuts and tells where it is.
- Each microphone goes through `Chain` in `dsp`, after cutting and before mixing. What was heard in Edit is what the MP3 holds.
- Anything new that is heard or shown in the MP3 belongs in `Episode::recipe`, or an old MP3 would count as up to date.
- Never set the size of a device's callbacks while we use that device: macOS locks up or falls silent. `Input` and `Monitor` keep to that, and `State::quiet` holds them back while something plays.
- Sounds are copied into `sounds/` of the show in stereo at -17 LUFS, which is -20 on each side like a voice. Every finished file is stereo at -16 LUFS and 128 kbps, with the voices in the middle; recordings have one channel for each microphone, or two for a stereo track. `Mix` lays them below the voices; the soundboard only notes a `Cue` in the take, so its sounds can still be moved out later.
- Tests that need the soundboard to be heard: output to "Loopback Audio", never to the loudspeakers.
- Never change the sample rate of a device: every other program would hear it.

- `crates/camera` talks to macOS, so it may use `unsafe`. `cargo run --release -p podbooth-camera --example film -- FOLDER SECONDS`
  records with every camera. It films whoever is there: ask or announce it, don't look at the pictures, and delete the files.
- `crates/net` is PodCasterNet. A PodBooth is known by its key (`net-key.pem`), never by name or address. What others send is only
  taken after pairing, and every text of theirs is trimmed. The hostmaster's state is compared and sent, not queued, so a new connection
  needs no history. Tests stay on 127.0.0.1; `here = true` in `net.toml` does the same for demos (`--example pair`).
- Two real computers: `--example meet` on both, without a window (see its first lines). On `mc1desktop` build it in
  `~/podbooth-build/source`; its firewall lets the home network in. It has a dead end among its addresses, so it is a good test. The
  firewall of Dave's Mac holds back programs that nobody allowed, so there the Mac can only be the hostmaster.
- Two programs recording together, without a microphone: two folders that know each other with `here = true`, the co-host's with
  `allowed = true`, both with `--input "Loopback Audio"`. `--record` waits until everyone is ready.
- macOS does not draw a window that is covered. A `--screenshot` of the teleprompter waits forever until its window is in front.
- `crates/voice` is live voice. `--example echo -- "Loopback Audio" 30 out.wav` measures the way from microphone to ear through real
  devices: that device gives back 14 % of what is played on it. Two windows: `voice = true` in both `net.toml`, and always
  `--output "Loopback Audio"`, or it comes out of Dave's loudspeakers.
- `--example speakers -- "Loopback Audio" voice.f32` in `crates/voice` measures how much of a voice comes back with and without echo removal.
- `crates/ai` talks to Ollama. `cargo run -p podbooth-ai --example ask -- cohost-morgan "A question"` asks a real model. Tests use a
  stand-in on 127.0.0.1. Anything that goes to listeners because of the AI passes `EpisodeInfo::public_notes`.
- `crates/web` is the web server. The admin area answers only on this computer, never through nginx or under another name. Pages have no
  scripts. Tests listen on 127.0.0.1 only: the firewall of macOS holds back a freshly built program on any other address.
- `PUBLISH=folder cargo test --release -p podbooth-app publish_it -- --ignored --nocapture` does what the Publish button does, with
  the last show of that folder and its `server.toml`. It really sends.

## Releases

Release early and often (Dave, 2026-12-31): finished work with passing automated checks goes out as a new version right away. Nobody
has to try it first. Connecting real PodBooths on several computers is the very last test (Dave, 2027-01-01): don't ask for it before. Testers give feedback afterwards. What is untested stands in the release notes as known, not as a question to Dave.

Versions count up by one in the last place: 0.2.2, 0.2.3, up to 0.2.99, then 0.3.1 up to 0.3.99, and so on. There is no 0.3.0
(Dave, 2026-12-31).

1. Raise the version in `Cargo.toml`, add it to `CHANGELOG.md`, commit and push.
2. `cargo xtask mac`, `cargo xtask linux`, `cargo xtask windows`: signed installers of that commit in `dist/`. Windows asks a person for
   the PIN of the YubiKey. Never store the PIN. The keys for Linux stay on `mc1desktop`.
3. New screenshots into `../html/mcaster1podbooth/images/`, with made-up shows, never Dave's own.
4. In `../ansible`: `pull-podbooth.yml`, then `deploy-podbooth.yml -e '{"notes": "What is new"}'`. It uploads what is in `dist/`, writes
   `version.json`, and checks the live answer of `api/updates.php`, which the app asks.
- The web server remembers for up to two minutes what a file was, or that it was missing. Wait that long after a deploy before comparing
  the downloads (seen 2027-01-01).
- Never upload another file under a version that is already out: raise the version.
- The app's icon is `crates/scene/src/app_icon.wgsl`. After `cargo xtask icons`, make `packaging/windows/app.ico` again too.
