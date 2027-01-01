# PodCasterNet: networked podcasting

Plan of 2026-12-31, for Dave to decide. Nothing of it is built yet.

Several PodBooths do one show together. One is the hostmaster and runs the show. The others are agents, each run by a person or by an
AI co-host. Guests join from a web page, without installing anything. The goal is the experience of a TV studio.

## Roles

| Role | Runs | Can |
|---|---|---|
| Hostmaster | PodBooth, exactly one in a show | Finds and assigns booths, rundown, scripts, recording, who is heard and seen, ends the show |
| Co-host | PodBooth as an agent | Own microphone, cameras, teleprompter, chat, raise a hand |
| AI co-host | PodBooth as an agent, with Ollama | Speaks when its rules or the hostmaster allow it |
| Guest | A browser | Green room, camera and microphone, chat, leaves when they like |
| Producer | PodBooth or a browser | Chat, rundown, talking into ears, letting guests in. Is never on air |

If the hostmaster's computer fails, every booth goes on recording itself. A co-host can take over; the old hostmaster comes back as an
agent. Two hostmasters in one show are refused.

## Finding each other

- A booth in PodCasterNet mode announces itself as `_podcasternet._tcp` (`mdns-sd`, which PodBooth already uses to find TVs).
- "Scan" lists what it hears: name of the booth, who sits there, version, free or taken. It does not probe other devices.
- Port: a setting, 9640 by default. It is not mentioned in the documents of our other products.
- Networks for guests in hotels and offices often block this. Then the address is typed in, or a code scanned.
- First contact: the hostmaster sees a six-digit code on the other booth and enters it. After that both know each other by their keys.
  Everything is encrypted with TLS. Nobody joins just by being in the same Wi-Fi.
- PodCasterNet is off until somebody turns it on. The firewall of the system asks once.

## What travels

| What | How |
|---|---|
| Assignment, scripts, scrolling, rundown, cues, chat, states | One encrypted connection for each booth, messages in order |
| Time | The hostmaster's clock, measured again and again, so that takes line up |
| Voices | Opus, about 20 to 40 ms in a good network |
| Pictures | H.264 from the chip of the computer, small for the preview, full size when on air |
| Recordings | Each booth records itself in full quality. After the show the files go to the hostmaster and continue after an interruption |

The last line decides the quality: a bad connection is heard during the show, never in the finished episode.

**Same room or not** is a setting. Four people at one table hear each other already, so no voice is played back, or it would echo. In
separate rooms everyone hears everyone but themselves (mix-minus).

## AI co-host

Measured on the M2 Max on 2026-12-31 with the installed model `cohost-morgan` (8B): the first word after 0.2 s, the first sentence after
0.5 to 1.6 s, 30 tokens a second. Loading the model takes 15 s, so it is loaded before the show.

1. **Hears** the show: speech to text on its own computer. Whisper on `candle` has to prove that it keeps up.
2. **Knows** its persona, the rundown, the notes, and what was said. Persona: name, character, knowledge, opinions, taboos, voice.
   Ollama models that are already there can be chosen.
3. **Takes its turn**: when named, when asked, after a pause, or only when the hostmaster presses its button. It stops when somebody
   talks over it. A limit keeps it from talking too long.
4. **Speaks** in a voice. To begin with the voices of the system; a natural voice in pure Rust has to be proven first.
5. **Is seen**, if wanted: a picture that moves with the voice. Later a talking character, as in the Blackthorn demo.

The hostmaster sees its next sentence before it is spoken and can stop it. It is an invented person, never the voice or face of a
real one without consent. Listeners are told, in the show and in the notes: Apple requires that when AI makes a material part of the
sound. Within that, it may sound as human as it can.

An 8B model makes things up. Facts belong into its notes, and the hostmaster has the button.

## Guests from outside

The guest opens a link, for example at a `studio` address of ours, with a code for this one show:

1. Name, consent to being recorded, choice of camera and microphone, test of both.
2. **Green room**: sees the program, chats behind the scenes, is talked to by the producer. Not on air.
3. The hostmaster brings them in. A countdown, a red border while on air.
4. The browser also records locally, and sends it in pieces. Is the connection bad, the recording is not.

Two ways to bring a picture in:

| | WebRTC, in the browser | RTMP, from OBS, vMix or an encoder |
|---|---|---|
| Delay | Under half a second | Two to five seconds, usually |
| For | Talking with each other | A second camera, a stage, a game, a prepared feed |
| Encrypted | Always | Only as RTMPS, otherwise just the key of the stream |

So an RTMP guest also keeps the web page open for talking. Nobody can hold a conversation with seconds of delay.

This needs a server on the internet: a Rust program for the page, letting people in, and passing voices and pictures on where a direct
way is blocked. **Where it runs, its address, ports and certificate are Dave's decision**, and nothing of the network changes before.

## What TV studios have, and the request did not name

| Feature | What it does | Step |
|---|---|---|
| Rundown | The show in segments with planned times, owner, script, clips and graphics. Drives everything else | 1 |
| Show clock, back-timing | Time left in the segment and the show, over or under | 1 |
| Cues | "30 seconds", "wrap up", "stand by", on one person's screen | 1 |
| Tally | Red: you are on air. Green: you are next | 1 |
| Ready check | Microphone, camera, disk, battery and connection of each booth before the start | 1 |
| Breaking news | Slides into the scripts and rundown while live | 1 |
| IFB, talkback | The producer talks into one ear or all, unheard by listeners | 2 |
| Mix-minus | Everyone hears all but themselves | 2 |
| Cough button, mute by the hostmaster | | 2 |
| Multiview | All cameras on one screen, with preview and program | 4 |
| Live switcher | Cut and fade, side by side, picture in picture, two to eight boxes as in news panels | 4 |
| Lower thirds, ticker, logo, clock, "LIVE" | Over the picture, live, from templates | 4 |
| Over-the-shoulder picture | Topic beside the host | 4 |
| Virtual background | Green screen first, without one later | 4 |
| Clips with countdown | Play video into the show, everyone sees how long it lasts | 4 |
| Instant replay, slow motion | The last 60 seconds of any camera | 6 |
| Telestrator | Draw on the picture | 6 |
| Scoreboard, standings, statistics | By hand first. Automatic needs paid data | 6 |
| Delay with a dump button | Drops the last seconds before they go out | 6 |
| Callers, questions and comments of viewers, polls | Checked by the producer before they are shown | 6 |
| Live captions | From the same speech to text as the AI | 6 |
| Several outputs at once | DNAS, YouTube, Twitch, Facebook | 6 |
| Everything recorded apart (ISO) | Each person and camera as a file, so the episode can be edited anew | 1, 4 |
| Spare plan | Standby picture, second hostmaster, recording goes on without network | 1, 6 |
| Prepared ads and sponsor notes | In the rundown, with proof when they ran | 6 |
| Remote cameras (PTZ), control by Stream Deck or MIDI | | later |
| As-run log, consent forms, roles and rights | For teams | 5, 6 |

## Steps, each a release

| Step | Version | Contents | New and hard |
|---|---|---|---|
| 1 | 0.3.0 | **The network**: scan, pairing, hostmaster and agents, assigning, scripts to each booth, chat, rundown, cues, tally, start and stop together, files come back by themselves | Clocks in step; a booth that drops out and comes back |
| 2 | 0.4.0 | **Hearing each other**: voices, mix-minus, talkback, cough button | Echo; `opus-pure` has to prove itself |
| 3 | 0.5.0 | **AI co-host** | Speech to text fast enough; a natural voice in Rust; taking turns |
| 4 | 0.6.0 | **The picture**: video between booths, multiview, live switcher, graphics | Much work for the graphics chip; Windows needs its own cameras and encoder |
| 5 | 0.7.0 | **Guests**: server, web page, green room, WebRTC, RTMP in | Server, rights, abuse |
| 6 | 0.8.0 | **On air**: live output, delay, replay, telestrator, scoreboard, callers, captions | Hours without a fault |

The order follows from what builds on what: 2 needs the connection of 1. The AI needs the sound of 2. Guests need the pictures of 4.
Step 1 alone already does what the request begins with: four booths, one Wi-Fi, each with its own script.

## Libraries

| For | Candidate | State |
|---|---|---|
| Finding booths | `mdns-sd` | In use |
| Encryption | `rustls` with `ring`; `rcgen` for the keys | In use; new |
| Voices | `opus-pure`, `ropus` or `opus-rs` | Pure Rust, to be compared |
| Echo | `sonora` or `aec3` | Pure Rust, to be compared |
| Calls | `str0m` with its `rust-crypto` feature | Pure Rust, to be tried |
| Speech to text | `candle` with Whisper | To be measured |
| Voice of the AI | System voices; a model on `tract-onnx` | To be proven |
| Ollama | HTTP with `ureq` | Code to follow in `Mcaster1AMP2/crates/ai` |
| RTMP | `Mcaster1DSPEncoder2/crates/rtmp` sends, `Mcaster1DNMS` takes | Own code |

100% Rust stays. One gap: Linux has no proven H.264 encoder in Rust, so Linux booths take part with voice, script and chat, and see
video only later.

## How each step is checked before release

Several PodBooths run on one computer, each with its own folder, on 127.0.0.1: pairing, wrong code, two hostmasters, a lost
connection, an old version, scripts to the right person. Trying it with real people, rooms and networks follows after the release.

## Decisions for Dave

1. Where the guest server runs, and its address. Only needed for step 5.
2. Is the AI's label in the show and the notes all right as described?
3. Free, or is PodCasterNet with guests a paid part? It costs bandwidth.
