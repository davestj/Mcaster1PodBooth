# Plan

A phase is released when the local tests pass. Extensive testing, and trying it with people, follows after the release (Dave, 2026-12-31).

| # | Phase | Contents | Exit test |
|---|---|---|---|
| 0 | Proof | Workspace, `xtask policy`, MP3 and AAC encoders compared, a window with the 3D scene, first icons | The encoders pass `REQUIREMENTS.md`; the scene holds 60 pictures per second while sound plays without a gap |
| 1 | Record | Shows, episodes, tracks, mixer, microphones, soundboard, markers, takes | One hour with 4 microphones, no gap; killing the app costs at most 1 second |
| 2 | Edit | Tracks with waveforms, trim, split, fades, effects, noise, silence, loudness, plugins | A real episode finished in PodBooth alone, within 0.5 LU of its target |
| 3 | Publish | Export, tags, chapters, feed, SFTP, WordPress, Buzzsprout, Transistor, Podbean, installer | The episode plays in Apple Podcasts and Spotify. **First public beta, if Dave agrees** |
| 4 | Words | Transcripts, captions, show notes, filler words, teleprompter | One hour of talk becomes a transcript on the Mac, without the internet |
| 5 | Online | Rust server: feed, scheduling, statistics, podcast website | A scheduled episode appears while the Mac is off |
| 6 | Together | Remote guests, live streaming | A guest on a phone joins by link, and both sides are recorded in full quality |

Phase 6 is planned in detail as **PodCasterNet** in `PODCASTERNET.md`, with six steps from 0.3.0 to 0.8.0.

## Crates

| Crate | Holds |
|---|---|
| `core` | Shows, episodes, editing steps, undo. No sound, no window |
| `audio` | Devices, recording, playback, mixer |
| `dsp` | Effects, loudness, noise reduction |
| `codecs` | Reading and writing sound files, tags |
| `plugins` | VST3 and Audio Units |
| `speech` | Transcripts |
| `publish` | Feed, SFTP, hosting services |
| `scene` | 3D scene and icons |
| `app` | The window |
| `server`, `guest` | Phases 5 and 6 |
| `xtask` | Policy check, icons, packages |

## State on 2026-12-29

| Phase | Works, with proof | Still missing |
|---|---|---|
| 0 | 3D booth: 6 ms per picture at 2560 x 1440 on an M2 Max. Icons. `xtask policy`. MP3 encoder: on one voice sample at 96 kbps at least as close to the original as LAME | Speed on an M1. Listening test by ear. AAC |
| 1 | Shows, episodes, takes, one file for each input of one device, or two inputs together as a stereo track, levels, markers. Soundboard: what is played becomes part of the take, 60 to 70 ms before the microphone would hear it on a loopback device. Hearing oneself on headphones: about 11 ms by what the devices tell, and 34 ms measured on a loopback device that needs 29 ms by itself; it switches itself off when speakers feed the microphone. `kill -9` during a take: 9.09 s were still there, and the next start brought them back | An hour with 4 microphones. Several devices at once. Mixer. Choosing the headphones in the app: it is the system's output |
| 2 | Tracks with waveforms, listening, jumping to markers, loudness and peak limiter in the finished file. Cutting, trimming, bringing back, undo, zoom: the recordings stay as they are, and cuts fade over 10 ms. An MP3 from before a change is never offered for publishing. For each microphone: volume, place from left to right, mute, less rumble, noise removal, even loudness. Fades at both ends. One hour with one microphone and all effects finishes in 39 s on an M2 Max. Music: any MP3, M4A, WAV, AIFF, FLAC or OGG as intro, outro, background or jingle; it goes down 14 dB below voices. Every finished file is stereo, 128 kbps at -16 LUFS | Moving parts, cutting one track alone, plugins. Listening tests by ear |
| 3 | MP3, feed, HTTPS PUT, SFTP, SCP, tested with real servers on this computer. Cover picture: any photo from 1400 x 1400, made square, sent along and named in the feed. Title, author, show, number, notes, cover and chapters inside the MP3, read by ffprobe | Chapters in the feed, hosting services, a real web server. Installers for macOS, Windows and Linux are signed and out since 0.1.1-alpha |

## Decided by Dave, 2026-12-29

1. `ring` is the one exception to 100% Rust.
2. Mcaster1Studio2 and Mcaster1DSPEncoder2 keep their own podcast plans. Don't touch them.
3. Reused code is copied into this project, with the commit it came from.
4. Git since 2026-12-29, when Dave asked for it. Finished rounds are committed and pushed regularly.
5. Every finished file is stereo.
6. Gold and Corp Blue lead.
7. Uploads by HTTPS PUT, SFTP and SCP.
8. Video for vloggers and video podcasters, with several cameras for several people: yes, in the order of `VIDEO.md`. The teleprompter
   comes first: on a second monitor, or on a TV that the system uses as a display.

## Open

The teleprompter works in windows, in Chrome at the size of a phone, and on Dave's Samsung Q70 over AirPlay (1920 x 1080 at 60 Hz,
seen by Dave on 2026-12-29). Still to be tried: a wired monitor, several monitors at once, a real Android device. macOS has no way for
an app to start AirPlay for a screen by itself, so the wizard guides and then notices it.

Google Cast is left out: Dave has no such device, and it needs a page registered with Google.

Free, or paid parts later? The online services of phase 5 cost money to run.
