# Video: vloggers and video podcasters

Evaluation of 2026-12-29, approved by Dave the same day.

**Built so far, macOS only:** the teleprompter for several people, and recording with several cameras at once, each into a file of its
own (`crates/camera`, `crates/app/src/cameras.rs`). A film knows its place in the take (`Film::at`), because pictures and sound are timed
by the same clock of the computer. Edit shows
the films, viewers see the camera that was chosen or that follows who talks (`crates/core/src/angles.rs`), and Publish makes the MP4
(`macos_movie.rs`). A test measures beeps against flashes in the finished file. Not tested: an hour, real people, a real clap.
Still to come from V1 and V2: importing video files, a logo in the picture, uploading the MP4.

## Before we began

PodBooth has no video at all: no camera, no video track, no video export, and the feed only names `audio/mpeg`. A video show can
use it for its sound only.

## What already helps

| We have | Why it matters for video |
|---|---|
| A separate recording for each microphone | We know who is talking, so PodBooth can choose the camera by itself |
| Cuts as a list, recordings never change | The same list cuts the cameras; nothing has to be rendered twice |
| Chapters, notes, cover, loudness | The same for a video episode |
| Encrypted uploads | Work for an MP4 too, but large files need to continue after an interruption, which we don't have |

`../Mcaster1DSPEncoder2` has working macOS code to copy, about 860 lines: cameras and screens (`video-in`) and H.264 in the chip of
the Mac (`h264`). Its `picture` crate has lower thirds, logos, subtitles and transitions. All of it stands on the system's own
interfaces, so it fits our 100% Rust rule. Nothing of it runs on Windows or Linux.

## The two audiences

| Need | Vlogger | Video podcaster |
|---|---|---|
| Cameras | One, often a phone or a file recorded elsewhere | Two to four, one for each person and one for the room |
| Editing | Take out pauses and mistakes, inserts from the screen or pictures | Switch cameras by who talks, side by side, lower thirds with names |
| Formats | 16:9 and upright 9:16 for Shorts, Reels and TikTok | 16:9, plus short upright clips to promote the episode |
| Words | Teleprompter, captions burnt in | Captions, transcript |
| Also | Picture for the thumbnail | An audio episode from the same edit |

The video podcaster is close to what PodBooth is. The vlogger shares half of it; travel films, many clips, music videos and color work
belong in Mcaster1MovieMate, which exists for that. PodBooth should hand a project over, not become a second MovieMate.

## Where it has to go

| Platform | What it takes | For us |
|---|---|---|
| YouTube | A feed only becomes a still picture with sound. Video has to be uploaded | Export first, upload from the app later (needs a Google sign-in and their review) |
| Spotify | Upload of MP4 with H.264 and AAC; recommended 1080p at 25 Mbit/s, under 10 GB and 4 hours | Export with that preset |
| Apple Podcasts | HLS video since iOS 26.4, only through hosting providers that take part | Not possible from one's own server. Through a provider's upload |
| Own website and other podcast apps | MP4 on the own server; `podcast:alternateEnclosure` can name it next to the MP3 | We can do this alone. To check: which apps play it |

An audio MP3 stays the main file of the feed, so no listener loses anything.

## Hard parts

1. **In step.** Camera and microphone run on clocks of their own and drift apart over an hour. It is the same problem as two
   microphones on two devices, so that comes first and serves both.
2. **Size.** One camera in 1080p at 12 Mbit/s is 5.4 GB for an hour. Space has to be checked before recording.
3. **Crash safety.** An ordinary MP4 is lost when the app dies. We need one in fragments.
4. **Windows and Linux.** Windows has Media Foundation, reached from Rust. Linux has no H.264 encoder that is both Rust and proven;
   it gets video last, or not at all.
5. **AAC.** On macOS and Windows from the system. In Rust the encoders are young.

## Proposal

| Step | Contents | Exit test |
|---|---|---|
| V0 | Two devices at once, kept in step | An hour on two devices, under 10 ms apart at the end |
| V1 | One camera with the voices, on macOS; import of video files from a phone; picture in Edit; same cuts; MP4 in 16:9 | An hour, sound and picture within 40 ms, `kill -9` costs under 2 seconds |
| V2 | Several cameras, automatic switching by who talks, side by side, names, logo | A two-person episode cut by PodBooth alone |
| V3 | Upright clips from a marked part, captions (needs transcripts, phase 4), thumbnail | A clip that is accepted by YouTube Shorts |
| V4 | Large uploads that continue, upload to YouTube (video on the own server and in the feed: done), handing over to MovieMate | A public episode on YouTube and on an own server |
| V5 | Windows | The tests of V1 on Windows |

V0 to V2 make PodBooth a video podcast studio. V3 makes it useful to vloggers.
