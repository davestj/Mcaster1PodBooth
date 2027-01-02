# PodCasterNet: networked podcasting

Plan of 2026-12-31, approved by Dave the same day: the order, all features of TV studios below, the label for the AI, and a web server
built into PodBooth. What is built stands in `CHANGELOG.md`; the web server
is `crates/web`, and the connections between PodBooths are `crates/net`.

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
- Port: chosen by PodBooth itself, see below, or set by hand. The announcement carries it, so nobody has to know it.
- Networks for guests in hotels and offices often block this. Then the address is typed in, or a code scanned.
- First contact: both screens show the same six digits, and both people confirm. They come from both keys and both secrets, so somebody in
  between would have other ones. After that both know each other by their keys.
  Everything is encrypted with TLS. Nobody joins just by being in the same Wi-Fi.
- PodCasterNet is off until somebody turns it on. The firewall of the system asks once.

## What travels

| What | How |
|---|---|
| Assignment, scripts, scrolling, rundown, cues, chat, states | One encrypted connection for each booth, messages in order |
| Time | The hostmaster's clock, measured again and again, so that takes line up |
| Voices | Opus at 96 kbps in packets of 10 ms over UDP, encrypted. Measured from microphone to ear on one Mac: 96 ms |
| Pictures | H.264 from the chip of the computer, small for the preview, full size when on air |
| Recordings | Each booth records itself in full quality. After the show the files go to the hostmaster and continue after an interruption |

The last line decides the quality: a bad connection is heard during the show, never in the finished episode.

**Same room or not** is a setting. Four people at one table hear each other already, so no voice is played back, or it would echo. In
separate rooms everyone hears everyone but themselves (mix-minus).

**Chat.** The hostmaster's PodBooth keeps the log and numbers it. A co-host says which number it saw last, and keeps what was written
there until it comes back in the log. Private messages pass through the hostmaster's PodBooth, which doesn't show them.

**Live voice** (`crates/voice`). All voices meet at the hostmaster, who sends each person the sum of everyone else. The keys of a voice
come over the TLS connection, one for each direction, new each time. The hostmaster sends first, to the address of that connection, and
the co-host answers where it came from, so only the co-host's firewall has to let PodBooth in, as before. Each packet also holds the
piece before, so a single loss is made good. The receiver waits longer after it ran dry, and comes closer to the present again in a
pause. Talkback, coughs and muting are noted as `Voice::hushed` in seconds of the take; a co-host's come along in `Offer::hushed`.
Somebody with loudspeakers has their echo removed (`sonora`, WebRTC's canceller in Rust) before the voice leaves their booth. Measured
through a real device: 20 dB less within two seconds, then up to 55 dB. While both talk at once the near voice loses 2 to 4 dB. The
recording is not touched and holds what the loudspeakers played; taking it out there too, with the others' tracks, is still to do.

**Running the show.** The rundown belongs to the episode (`EpisodeInfo::rundown`), and only the hostmaster has it. `Desk.running` tells
a booth the segment, whether its person is on or next, and when the segment ends on the hostmaster's clock. So nothing has to be sent
every second. Breaking news is a paragraph that begins with `BREAKING:` or `BREAKING, Name:`, so it needs no message of its own.
"You are on" follows the rundown; the red dot means that the recording runs.

**Recording together.** `Desk.record` names the recording that runs, `Desk.stop` the last one that the hostmaster ended. Neither means
go on, as the hostmaster may have failed. A co-host who allowed it records into an episode of the same name on their computer and
notes when it began and ended on the hostmaster's clock (`Joint` in the take). The clock is asked for every two seconds, and the
fastest answer of the last minute counts. What a co-host has is told in `Ready.offers`; the hostmaster fetches what its takes don't
have yet, over a second connection, and `codecs::fit` writes it as a track as long as its own. Films stay with the co-host for now.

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

**In use since 0.2.11:** the chat part. The AI sits with the hostmaster (`crates/app/src/cohost.rs`, `crates/ai`), as the member `ai`
of the chat, so older PodBooths show it too. It answers when its name is written, or privately. `remembered` keeps private messages out
of answers for everyone. `EpisodeInfo::ai` holds who helped during a recording, and `public_notes` tells the listeners. On `mc1desktop`
there is no graphics card: the smallest model took 10 s, and two larger ones gave nothing within 28 s (2027-01-01).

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

The page comes out of PodBooth itself, see the next part. There is no service of ours in between.

## The web server inside PodBooth

PodBooth is its own web server, as our other products are. It serves everything that a browser sees, and the other booths:

| Part | Who | From where |
|---|---|---|
| Admin: show, people, booths, chat, settings, the wizard for nginx | The hostmaster, with a password | At first only this computer |
| Guest: invitation, green room, show | Who has an invitation | Local network, or the internet once it is set up |
| Teleprompter pages | Who has the code, as today | Local network |
| PodCasterNet | Paired booths | Local network, on a port of its own: who takes part needs no password for the web, and a browser can't reach it |

- **Port:** the first free one from 8000 to 9999, tried by opening it. It is remembered, because nginx points to it. If another program
  has it at the next start, PodBooth says so and offers a new one, and never changes it silently.
- **HTTP and HTTPS.** Plain HTTP only answers on `localhost`. Everything else is HTTPS with a certificate that PodBooth makes itself.
  Browsers warn about such a certificate once. They give camera and microphone only to `localhost` and HTTPS, so guests need one or the
  other.
- **Name:** the user's choice, such as `studio.example.com`, for links and the certificate.
- Off until turned on. Login: password first, a limit on attempts, sessions that end, protection against forged requests. Pages for
  guests can never reach the admin.

### Going public: wizard for nginx and Let's Encrypt

In the admin area, on `localhost` first:

1. Name of the site. PodBooth looks up where it points.
2. Where nginx runs: on this computer, or on another one in the network. That decides the address nginx passes on to.
3. PodBooth writes the nginx site for it: pass on to its port, WebSocket, large uploads, the real address of the visitor.
   It also shows the commands for `certbot`, which gets the certificate from Let's Encrypt and renews it.
4. The user copies or downloads them. PodBooth does not change a server, a router or DNS by itself.
5. Test: PodBooth asks its own public address with a code that only it knows, and says what is missing: DNS, port 80 or 443, nginx,
   certificate, or WebSocket.
6. Only then does it accept guests from outside. It trusts the visitor's address only from that nginx.

**Calls do not go through nginx.** It passes on pages and chat, but WebRTC sends voices and pictures over UDP. Guests from outside need
one UDP port that the router passes on to PodBooth. Where a company blocks UDP, a relay is needed. The wizard says which case it is.
RTMP needs a port of its own too.

## What TV studios have

All of it is part of the plan (Dave, 2026-12-31).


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

## Steps

Each step goes out in several small releases, whenever a part of it works. Versions just count on: 0.2.2, 0.2.3, up to 0.2.99, then
0.3.1 (Dave, 2026-12-31). So no step is tied to a number.

| Step | Contents | New and hard |
|---|---|---|
| 1 | **The network**: web server with admin and the wizard for nginx, scan, pairing, hostmaster and agents, assigning, scripts to each booth, chat, rundown, cues, tally, start and stop together, files come back by themselves | Security of the server; clocks in step; a booth that drops out and comes back |
| 2 | **Hearing each other**: voices, mix-minus, talkback, cough button | Echo; `opus-pure` has to prove itself |
| 3 | **AI co-host** | Speech to text fast enough; a natural voice in Rust; taking turns |
| 4 | **The picture**: video between booths, multiview, live switcher, graphics | Much work for the graphics chip; Windows needs its own cameras and encoder |
| 5 | **Guests**: web page, green room, WebRTC, RTMP in | Calls through routers, rights, abuse |
| 6 | **On air**: live output, delay, replay, telestrator, scoreboard, callers, captions | Hours without a fault |

The order follows from what builds on what: 2 needs the connection of 1. The AI needs the sound of 2. Guests need the pictures of 4.
Step 1 alone already does what the request begins with: four booths, one Wi-Fi, each with its own script.

## Libraries

| For | Candidate | State |
|---|---|---|
| Finding booths | `mdns-sd` | In use |
| Encryption | `rustls` with `ring`; `rcgen` for the keys | In use; new |
| Web server | `axum` on `tokio`, pages in Rust | New here, in use in `Mcaster1DNMS` |
| Voices | `opus-pure` | In use. Decoded by libopus it is as good as libopus itself; `ropus` needs a C compiler, `opus-rs` is its older relative |
| Echo | `sonora` | Pure Rust, in use |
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

## Decided by Dave, 2026-12-31

1. The order of the steps.
2. Listeners are told that the AI host is an AI: in the show, in the notes and in the picture.
3. The server is inside PodBooth, and the user chooses its name. nginx with Let's Encrypt in front of it for the internet.
4. All features of TV studios listed here.

If PodBooth goes to Apple's App Store: apps there run in a sandbox and get their updates from Apple. That version needs the rights for
network, camera and microphone, and no update check of its own. To be looked at before listing it.

Open: is PodCasterNet free, or partly paid?
