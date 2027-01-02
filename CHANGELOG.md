# What's new in Mcaster1PodBooth

## 0.2.12-alpha - 2027-01-01

- PodBooth opens on a Windows computer that protects its folders against ransomware ("Controlled folder access"). Windows keeps programs
  it doesn't know out of the music folder, and PodBooth ended there without a word.
- Shows are not in the music folder any more. New places, made by the installers and by PodBooth if they are missing:
  - Windows: `Shows` and `Settings` in `C:\Program Files\Mcaster1PodBooth`.
  - macOS and Linux: shows in `~/PodcastShows/Mcaster1PodBooth`, and the settings of each user in `~/etc/Mcaster1PodBooth`.
  - macOS and Linux: the PodCasterNet settings of a hostmaster in `/etc/Mcaster1PodBooth`, for the whole computer.
- Preferences, Files still lets you choose any other folder for your shows, and now tells at once if PodBooth can't write there.
- Shows from older versions move there when PodBooth opens for the first time, all at once. If they can't, as when an older PodBooth is
  still open or the new place is on another disk, they stay where they are and open from there.
- The Windows installer can allow PodBooth in folders that Windows protects, if that protection is on and you choose it. Uninstalling
  takes it back. Without windows: `/S /ALLOW`.
- When PodBooth can't open, for this or any other reason, a message says why. Before, one only saw it in a terminal.

## 0.2.11-alpha - 2027-01-01

- AI co-host: a model in Ollama, on this computer or another one, sits in your show. Choose it in Preferences, AI co-host, where the
  models and characters that Ollama has are listed. PodBooth wakes it before the show, as that can take half a minute.
- It knows the show, the notes, the script, its own lines, and which segment of the rundown is on.
- It answers in Backstage when somebody writes its name, or writes to it privately. What was private never goes into an answer that
  everyone reads.
- It always has (AI) behind its name. When it helped while you recorded, the notes for listeners say so, and Plan shows that line.
- It writes and has no voice yet. Facts it tells can be wrong.
- With Ollama on another computer, the script and the chat go there without encryption. Preferences says so.

## 0.2.10-alpha - 2027-01-01

- Preferences: one window for everything about PodBooth, behind a button that says so, or Cmd and comma (Ctrl on Windows and Linux).
  Its pages are General, Sound, Teleprompter, PodCasterNet, Web server, Files and About.
- New there: choose the headphones or loudspeakers that PodBooth uses, where it always took the system's choice before.
- New there: keep shows and recordings in another folder, for example on a larger disk. Nothing is moved or deleted.
- New there: ask for a new version when PodBooth starts. It is off until you turn it on.
- Live voice works with loudspeakers: "Remove echo" in Backstage takes what they play out of your microphone, so the others don't hear
  themselves come back. It turns itself on when the system says that you listen on loudspeakers, and you can switch it yourself.
- Headphones still sound best. Recordings are never changed, so a recording made beside loudspeakers also holds the other voices.

## 0.2.9-alpha - 2027-01-01

- Live voice: everyone in the show hears everyone else on headphones, and never their own voice coming back. Turn it on in Backstage, on
  each PodBooth: nobody's microphone goes out before they turned it on themselves, and a word at the top shows it all the time.
- A word in the ear: the hostmaster holds "Talk to" for one person, or the T key for all co-hosts. The episode leaves it out.
- Cough button, or the C key, as long as it is held. It works for a recording alone too.
- The hostmaster can mute anyone.
- The recordings keep all of it. What was hushed is only noted in the take, for co-hosts too, and "Put back in" in Edit brings it back.
- Voices are encrypted with new keys for every connection, take a way of their own, and a lost packet is not heard. About 0.1 seconds
  from one microphone to the other person's ear, measured on one Mac.
- Everyone needs headphones: there is no echo cancellation yet. Leave live voice off if you sit in one room.
- Update all PodBooths of a show: older ones have no live voice.

## 0.2.8-alpha - 2027-01-01

- Fixed: "Connect" often failed when the other computer is in more than one network, as with cable and Wi-Fi at once, a VPN or Docker.
  PodBooth now tries all its addresses, also those that it learns only while connecting, and takes the one where the right PodBooth
  answers.
- If a firewall holds PodBooth back on the other computer, the message says so, and where to allow it on a Mac.
- Tried for the first time between two computers, a Mac and a Linux computer: found by itself, connected, script and chat both ways,
  and connected again after an interruption.

## 0.2.7-alpha - 2027-01-01

- Rundown in Plan: the show in segments, each with a planned time and the person who is on.
- Show clock in Record: the time left in the segment and in the show, and how early or late you are. It starts with the recording, or
  with "Rehearse". The N key goes to the next segment, and each segment becomes a chapter.
- "You are on" in red and "You are next" in green, with the segment and its time left, on every teleprompter: monitors, TVs, phones,
  browsers and other PodBooths.
- Breaking news: type it once, for everyone or for one reader. It slides into all scripts in gold, right behind the paragraph that is
  being read, and into the rundown while that runs. What is being read stays where it is.
- Update all PodBooths of a show: older ones don't show the lights and the clock.

## 0.2.6-alpha - 2027-01-01

- Recording together: the hostmaster presses Record once, and every PodBooth of the show starts and stops. Each one records its own
  microphones in full quality, also while the connection is gone.
- Afterwards the recordings come to the hostmaster by themselves, and go on where they were after an interruption. They are lined up
  to the hostmaster's own, also when microphones run at different sample rates or not equally fast, and appear as tracks in Edit.
- A co-host has to allow it first, in PodCasterNet or in Record, and can stop at any time.
- Ready check in Record: each co-host's microphone, its level, and the time that fits on their disk.
- Fixed: after changing the name, the role or the port, PodCasterNet and the web server sometimes said that another program uses the
  port.
- Fixed: on Windows, the reason why a PodBooth turned another one away could get lost.

## 0.2.5-alpha - 2026-12-31

- Backstage: a chat for everyone in the show, which listeners never see. Write to all, or privately to one person. What is written
  while a PodBooth is away arrives when it is back. The button at the top counts new messages.
- Cues: "Stand by", "1 minute", "30 seconds", "Wrap up" or your own words, large on the teleprompter of one person or of all, for
  eight seconds. They show on other PodBooths, TVs, monitors, phones and browsers, and work without PodCasterNet too.
- Update all PodBooths of a show: 0.2.4 still gets its script, but no chat and no cues.

## 0.2.4-alpha - 2026-12-31

- PodCasterNet: several PodBooths do one show. Open it in Settings, or with "Other PodBooths" beside the teleprompter. One is the
  hostmaster, the others are co-hosts.
- The hostmaster's list shows every PodBooth in the network that has PodCasterNet on. Where a network doesn't allow that, type the
  address that the other one shows.
- Connecting two takes two people: both screens show the same six digits, and both confirm. After that they know each other by their
  keys, everything between them is encrypted, and they connect by themselves.
- The hostmaster chooses who sits at which PodBooth. That person's script opens there by itself and rolls with everyone else's, with
  their letter size, the red light while recording, and their own choice of screen.
- If the connection breaks, the script goes on, and PodBooth connects again.
- Chat, and recording on all PodBooths together, come next. Each PodBooth still records for itself.
- Fixed: when a connection broke at an unlucky moment, publishing with SFTP or SCP could wait forever instead of connecting again.

## 0.2.3-alpha - 2026-12-31

- PodBooth is now a web server of its own, the first part of PodCasterNet. Switch it on in Settings, Web server. It takes a free port
  from 8000 to 9999, keeps it, and speaks HTTP on this computer and HTTPS in your network, with a certificate that it makes itself.
- Admin area in the browser of this computer, with a password.
- Going public: a guide writes the settings for nginx, shows the commands for a free certificate from Let's Encrypt, and then tests
  your public address step by step.
- Guests and other PodBooths can't join yet. That comes next.

## 0.2.2-alpha - 2026-12-31

- Publishing survives a broken connection. PodBooth connects again by itself and says so meanwhile. With SFTP it goes on where it was,
  even when you publish again later; with SCP and HTTPS it sends only the file again that was on its way.

## 0.2.1-alpha - 2026-12-31

- With HTTPS, PodBooth now tries the login before it makes the MP3 and the video, as it already did with SFTP and SCP.

## 0.2.0-alpha - 2026-12-29

- Cameras, on the Mac: record with several at once, an iPhone included. Switch them on in Record, give each a name, and they start and
  stop with the sound. Each writes a file of its own, which survives a crash up to the last second. If a camera fails, the sound goes
  on and the camera is tried again.
- Edit shows what each camera saw, together with the sound. Click a picture to show that camera from there on, or let PodBooth
  follow who talks.
- Publish makes a video of the episode: MP4 in 1080p with the sound of the MP3, all cuts and the chosen cameras, and the cover of the
  show during intro and outro music.
- Publishing takes one click: PodBooth checks the server, makes the MP3 if it is missing or older than your last change, and sends
  everything. For a take with cameras it also makes and sends a smaller video in 720p, about 1.2 GB for an hour, and names it in the
  feed for podcast apps that play videos. One checkbox leaves the video out.
- A click on a camera whose recording has a problem is no longer lost.
- Names on screen: whoever appears in the video gets a name and a second line for a few seconds. Everyone shows up to four cameras
  together in one picture.
- Smaller text, buttons, fields and icons, so more fits on the screen. Settings still makes everything larger, up to 200 percent.
- Teleprompters for up to eight people, each with a name, a screen, a letter size and mirroring of their own, all rolling together.
  A paragraph that begins with a name stands out on that person's screen, and anyone can have a script of their own.
- Connect a screen: a guide for a TV over Wi-Fi (AirPlay on the Mac), a monitor with a cable, or an Android phone or tablet, an iPad
  or a TV with a browser, by scanning a code. PodBooth notices the new screen by itself and shows a test picture on it.
- Teleprompter: write a script for each episode in Plan, and show it in Record on a second monitor, on a TV that the system uses as a
  display, or in a window. Speed in words a minute, size of the letters, mirror image, and rolling along with the recording. Space,
  the arrow keys and remote controls for slides work too.

## 0.1.1-alpha - 2026-12-29

- Check for updates in Settings, and `--check-updates` on the command line. Nothing about you is sent.
- Record a mixer or a stereo microphone as one stereo track.
- Hear yourself on your headphones while you record, in stereo. It switches itself off when speakers feed the microphone.
- Place each voice between left and right.
- A new icon: the microphone in its booth, drawn in 3D.
- Installers: macOS for Apple silicon and Intel, Windows, and Debian and Ubuntu, all signed.

## 0.1.0-alpha - 2026-12-29

- Shows, episodes and takes, with one 24-bit file for each microphone. A take survives a crash.
- Soundboard on F1 to F12, music under the voices, intro and outro.
- Cutting and trimming that never changes a recording, with undo.
- For each voice: volume, noise removal, even loudness, less rumble. Fades at both ends.
- Stereo MP3 at -16 LUFS with title, cover and chapters inside.
- Publishing with the feed by HTTPS PUT, SFTP and SCP, always encrypted.
