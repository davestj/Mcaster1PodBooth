# Scope

Read from the code of Studio 0.4 and DSPEncoder 1.x on 2026-12-29. Nothing was run.

| Feature | What exists | In PodBooth | Phase |
|---|---|---|---|
| Shows and episodes | Web studio: shows, seasons, numbers | New, as folders | 1 |
| Recording | Studio: everything in one file, no separate microphones | One track per microphone, takes, markers | 1 |
| Mixer | Studio: faders only move meters | Real mixer | 1 |
| Microphone | Studio: push-to-talk, gate, cough button | Rebuilt, with a soft cough button | 1 |
| Soundboard | Studio: plays outside the mixer | Pads in the mixer; music ducks under voices | 1 |
| Sound of another app | DSPEncoder2, macOS 14.2 and later | Reused | 1 |
| Editor | Studio: stub. Web: cut, trim, fades, undo | Several tracks, waveforms, ripple delete, unlimited undo | 2 |
| Voice effects | DSPEncoder2: EQ, AGC, voice processor, enhancer | Reused, plus de-esser and noise reduction | 2 |
| Silence removal | None | New | 2 |
| Loudness | Studio: approximate | Exact | 2 |
| Plugins | MovieMate: VST3, Audio Units | Reused | 2 |
| Export | Studio: simulated in the podcast surface | MP3, AAC (M4A), WAV and FLAC, with tags and cover | 3 |
| Chapters | Web studio | In MP3 files and in the feed | 3 |
| RSS feed | Studio: the best of several | Merged, with checks before publishing | 3 |
| Publishing | DSPEncoder: SFTP, WordPress, Buzzsprout, Transistor, Podbean; never called | HTTPS PUT, SFTP and SCP, then the hosting services. Progress, retries, real results | 3 |
| Transcripts | Web: Whisper through a Python tool | Whisper in Rust, on the user's computer | 4 |
| Captions | Studio, web: SRT, VTT | Ported | 4 |
| Show notes | Studio: templates, HTML, Markdown | Ported, with suggestions from the transcript | 4 |
| Filler words | None working | Marks "um" and "uh", removes with one click | 4 |
| Teleprompter | Studio (church) | Ported, for scripts and talking points | 4 |
| Feed hosting | Web studio | Rust server | 5 |
| Scheduling | Web: publish queue | Works while the computer is off | 5 |
| Download statistics | Web: downloads, countries, apps | Ported | 5 |
| Podcast website | Web studio | Ported | 5 |
| Remote guests | Web: guest records locally, no live sound | Live sound, plus local recording for quality | 6 |
| Live streaming | DSPEncoder2 | Reused, to Mcaster1DNAS, Icecast2 and Shoutcast | 6 |
| Video, ads | Web studio | Later, decided separately; video is evaluated in `VIDEO.md` | - |

## Not to repeat

- The web studio marks episodes on Apple, Spotify, Podbean and Buzzsprout as published without sending anything. Apple and
  Spotify read the feed, so PodBooth says "in your feed" for them.
- The SFTP code of DSPEncoder does not check the server's key.
- The publishing code builds JSON from text without escaping, so a quotation mark in a title breaks it.
- Google Podcasts has shut down and is left out.
- The old calls to the hosting services are a starting point only. Check each against the service's current documents.

## Code to reuse

| From | Commit | What |
|---|---|---|
| Mcaster1DSPEncoder2 | `e366470` | `dsp`, `capture`, `app-sound`, `flac`, `icy2`, `stream-out` |
| Mcaster1MovieMate | `9b7f3ff` | Editing steps and takes from `moviemate-core`, recording from `moviemate-audio`, `moviemate-plugins` |

MovieMate's `moviemate-media` uses FFmpeg, and DSPEncoder2's MP3, Opus, Vorbis and AAC drivers use C libraries or the
system's encoder. They are not taken.
