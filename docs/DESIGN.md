# Design

Dave, 2026-12-29: follow the brand guidelines at mediacast.one. Modern, immersive, intuitive, easy to use and to see.
Responsive. High-resolution 3D graphics, imagery and icons.

Brand source: <https://mediacast.one/press.php>, read on 2026-12-29. If this file disagrees, that page wins.

## Brand

**MC1 Gold and Corp Blue lead** (Dave, 2026-12-29), with Mcaster Blue, DNAS Green and Mcaster Cyan mixed in. The same idea
as the "MC1 Gold" theme of Mcaster1Studio2.

| Role | Name | Color | Use in PodBooth |
|---|---|---|---|
| Lead | MC1 Gold | `#ffc42e` | The main button, outline of what is selected, focus, played part of a track |
| Lead | Corp Blue | `#1565c0` | Ordinary buttons and what is selected, as a fill with white text |
| Ground | MC1 Navy | `#0d2342` | Panels |
| Accent | Mcaster Blue | `#0ea5e9` | Links, progress, light of the booth |
| Accent | DNAS Green | `#22c55e` | Ready, good level, done, markers |
| Accent | Mcaster Cyan | `#06b6d4` | Waveforms |
| Alarm | red of the page's "Don't" list | `#ef4444` | Recording, clipping, errors. Nothing else |

All but the red are named on the page. The uses are ours, and all values are in `crates/app/src/theme.rs`. Window background, dark: `#081a33`, as in Mcaster1DNMS.

- **Type:** the system font. Headings weight 800, subheadings 600. Timers and numbers in SF Mono, Monaco, Menlo or Ubuntu Mono.
- **Names:** Mcaster1, CasterClub, MediaCast One, always written like this. The app is **Mcaster1PodBooth**.
- **Logo:** never recolored, distorted, turned into 3D or placed on a busy picture.

### Contrast, calculated

Text needs 4.5:1, large bold text 3:1.

| Pair | Ratio | Rule |
|---|---|---|
| `#eef5ff` text on navy | 14.3 | Normal text |
| `#a9bfdc` text on navy | 8.4 | Secondary text |
| Navy text on gold | 9.9 | **Main buttons** |
| White text on Corp Blue | 5.7 | **Ordinary buttons** |
| White on Mcaster Blue | 2.8 | Never. Text on it is navy, 5.7 |
| Corp Blue on navy | 2.7 | Never for text in the dark theme |
| White on red | 3.8 | Only large and bold, such as REC |
| Corp Blue on `#f4f8fd` | 5.4 | Links in the light theme; Mcaster Blue there is only 2.6 |

## The idea: you are in the booth

The window is a recording booth. A 3D scene with a studio microphone, soft light and depth sits behind the controls and
reacts to the voices. Controls are on dark glass panels in front of it, so text is never directly on the scene.

- **Ready:** warm gold light from the left, blue from the right.
- **Recording:** the on-air lamp and the edge of the window glow red, and everything not needed fades back.
- **Editing and publishing:** the scene steps back behind the work.

Four rooms, always in the same order, on one bar: **Plan, Record, Edit, Publish.** An episode moves through them from left to right.

## Easy to use

- One main button per screen. In Record it is the largest thing on it.
- First recording within two minutes of the first start: choose a microphone, say something, press Record.
- Everyday words: "Make voices clearer", with the exact values behind **Details**.
- Everything can be undone. Deleting a recording asks first.
- Errors say what happened and what to do next.
- Space plays, R records, M sets a marker. Every key is shown in its tooltip and can be changed.

## Easy to see

- Normal text 12 points, never below 11, as in the Mac's own apps (Dave, 2026-12-29: three sizes smaller than at first). The recording
  timer at least 42.
- Size from 80 to 200 percent. Dark theme first, light theme and high contrast from the first beta.
- State is never shown by color alone: it also has a word or a shape.
- Click areas at least 24 points, and 44 in the guest page.
- Everything works with the keyboard and has a name for screen readers.

## Responsive

Sizes are the width of the window in points, after scaling.

| Size | Width | Rooms | Record | Edit |
|---|---|---|---|---|
| Compact | 640 to 839 | Icons at the bottom | Timer, button and meters; soundboard as a drawer | One track large, others small; details as a sheet |
| Regular | 840 to 1259 | Bar with names | Mixer below, soundboard at the side | All tracks, details at the side |
| Wide | 1260 and more | Bar with names | Scene, mixer, soundboard, notes together | Tracks, transcript and details together |

- Smallest window: 640 x 480. The Record button and the timer are always visible, at every size.
- Panels move and fold. Nothing is cut off or shrunk, and nothing disappears without another way to reach it.
- Resizing never interrupts sound or loses a selection.
- The guest page starts at 320 points wide, for phones, upright and sideways.
- Tests take a picture of every screen at 640, 960, 1440 and 2560, at 100 and 200 percent.

## 3D graphics and icons

- **Live scene:** drawn by the graphics card through `wgpu`, at the full resolution of the screen, with real light, reflections and edge smoothing.
- **Icons:** modelled in 3D by us: microphone, headphones, on-air lamp, faders, pads, scissors, waveform, antenna. One set,
  same light from the upper left, same materials: navy metal, brand color glow, glass.
- **Resolution:** originals at 2048 x 2048. Delivered at 1, 2 and 3 times each size, so they stay sharp on Retina and 4K. Never enlarged.
- **Small sizes:** below 24 points a simpler version of the same shape, since fine 3D detail turns to mush there.
- **App icon:** a microphone in a glass booth, 1024 x 1024.
- **Pictures:** cover templates, empty screens and help pictures in the same style. All our own work or licensed for it, and recorded in `docs/CREDITS.md`.
- **Tools:** drawn by our own Rust renderer (`cargo xtask icons`), so any icon can be made again at any size.

### Limits

- Sound comes first. If drawing falls behind, the scene gets simpler. Sound never waits for it.
- 60 pictures per second on an M1 at 2560 x 1440, with no more than a quarter of the graphics card in Record.
- The scene pauses when the window is hidden, and slows down on battery.
- **Reduce motion** and **Plain background** are in Preferences, and the system's own setting for motion is followed.
