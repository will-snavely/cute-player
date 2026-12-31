# cute-player

Runs [cute](https://github.com/will-snavely/cute) cue lists live: load a
show file, press GO.

**Status: early.** The cue engine runs every behavior in cute's
[RUNTIME.md](https://github.com/will-snavely/cute/blob/main/RUNTIME.md) and
passes all of cute's conformance cases. Audio cues play, from the command
line and the desktop app; the desktop app shows video and image cues.
Script cues run, sandboxed. Lighting runs on time but isn't output yet.

## Goals

- **Stable.** A show must not stop because of the player. The engine runs
  apart from any UI, never touches the network during a show, and checks
  everything it can before the first GO.
- **Runs anywhere.** Windows, macOS and Linux first; phones and tablets
  later, starting as remote controls.
- **Fits the hardware it's given.** A show names logical outputs; each
  machine maps them to its own devices, and the player reports anything
  missing before the show instead of failing in it.

## Layout

| Path | What |
|---|---|
| `crates/cute-engine` | Show loader and cue engine. No audio, no UI: it decides what happens when, and how loud. Also the `Runner`, which hands the engine's events to outputs, editing a show with undo (`edit`), reading and saving show files as cute writes them (`showfile`), and the script cue sandbox (`script`, Luau through mlua). |
| `crates/cute-audio` | Decoding (symphonia), the real-time mixer, device output (cpal), and `AudioOutput`, which plays audio cues (and videos' sound). Also the device patch and keeping several interfaces in time (`patch`, shared by the app and the command line), patch files (`patch_file`), finding and loading a show's media, and reading video lengths. |
| `crates/cute-video` | `VideoOutput`, which plays video and image cues by telling a renderer what to show and when. |
| `crates/cute-player-cli` | The `cute-player` command. |
| `app/` | The desktop app (Tauri 2): a React page in `app/src`, its native side in `app/src-tauri`. |
| `conformance/` | cute's conformance cases, copied from cute (`scripts/sync-conformance.sh`). |

### Outputs

The engine runs every cue's timing: waits, continues, fades, groups,
stops, and script cues (which only drive the show). Anything a cue does
beyond that (making sound, showing video, and later sending lighting) is
done by an **output**: a
`CueOutput` added to the `Runner`. An output says which cues it plays, gets
their events (start, action, end, stopped, paused, resumed) as the engine
makes them, and can end a cue when it has played out. Audio and video are
the outputs so far (a video cue has both: audio plays its sound, video its
picture); cues no output plays still run on time, and are listed before the
show.

### Script cues

A script cue runs a short [Luau](https://luau.org) program when its action
starts (RUNTIME.md §4.4): it can GO, start, stop, pause and resume cues,
move a playhead, ask what's running, and pick at random. The engine runs it
itself, at once and in no show time, so its calls land exactly as start and
stop cues' do. A show file is passed around like a document, so a script
gets nothing else:

- a new Luau state for every run, holding only §4.4's allowlist: no files,
  network, processes, clock, `loadstring`, `getfenv`, `debug` or player
  internals; nothing carries over between runs;
- at most 16 MB of memory, and about 10 ms of work, counted by Luau's
  interrupt (loop back-edges, calls and string matching), with a 250 ms
  wall-clock backstop; past the limit every interrupt fails, so `pcall`
  can't outlast it;
- an error (or a limit) ends that script only: what it did stands, the
  show goes on, and the app shows the message with the cue and line.

Every script must compile before the show: a show whose script doesn't is
refused at load, naming the cue and line. `show.log` and `print` go to the
event log. The inspector shows a script read-only; edit scripts in cute's
editor. Building without the `scripts` feature of `cute-engine` leaves Luau
out; such a build refuses shows with script cues.

### How sound is played

- A sound up to 30 seconds long is decoded into memory when the show
  loads, so a GO never waits on the disk. A longer one streams: loading
  only opens it, reads how long it is and decodes its first 4 seconds
  (from where its cue starts), which play at once while a background
  thread decodes the rest from disk, about 4 seconds ahead. If the disk
  can't keep up, what's missing plays as silence and the log says how
  much. A damaged spot late in a streamed file is found only when it
  plays. Rendering (`cute-player render`) decodes everything whole. The
  30-second limit is a setting of each computer: the app's Audio menu
  (Stream sounds longer than…, from the next show opened) or `run
  --stream-over SECONDS` (or `never`).
- The engine runs on the sound device's clock, a little ahead of what is
  heard (`--lookahead`, 50 ms by default), so each sound starts on its exact
  sample. A GO is heard that long after it's pressed.
- The audio thread never blocks or allocates: it gets commands through
  lock-free queues and hands back what it's done with. Level and rate
  changes glide to their targets, so they never click.
- Routing: a cue's matrix and send levels (cute's `outputs`) feed the
  show's logical outputs; the show's `audio.devices` map them to device
  channels, or else the outputs' channels go to the device's in order. The
  devices are patched onto this computer's interfaces (the desktop app's
  device patch, or the command line's `--device` and `--patch`): by default
  each plays on the interface of the same name, and if none is connected
  the first plays on the main interface, on the channels the show gives it.
- Several interfaces: each gets its own mixer and stream, and a sound plays
  in the mixers its outputs reach. The main interface's clock is the
  show's. Every interface has its own crystal, so the others drift (a few
  milliseconds a minute) and start at different moments: each is kept in
  time with the main one, as heard (allowing for their latencies). A big
  gap, as when it starts, is jumped; drift is trimmed by running it a touch
  faster or slower (at most 0.2%, a few cents: below hearing), which it
  learns. A wobble in a callback's timing is ignored unless it lasts. The
  app's Audio menu, and `status` on the command line, show how far each is
  from the main one.

A cue played at another rate keeps its pitch unless its keep pitch is
off (cute's default is on): the sound is stretched in time from short
overlapping slices of the file, matched so they join smoothly. At rate 1
it plays the file directly, as it does with keep pitch off.

A file at another sample rate than the device, or played at another rate,
is read between its samples by windowed-sinc interpolation (32 frames
around each point), flat to about 20 kHz. Played faster than the device
can hold, the frequencies it can't play are taken out first rather than
folding back as aliasing. A file at the device's rate, at rate 1, plays
sample for sample.

Not yet: choosing buffer size or sample rate.
Timing between interfaces rests on the latency each stream reports, so it
is only as good as the driver's figure: on Windows (WASAPI) the measured
offsets hold to about 0.01 ms, but a driver that misreports its own
latency would still be off by that much.

Planned: MIDI/OSC/timecode triggers, lighting (Art-Net, sACN, USB DMX).

### How video is shown

The desktop app shows video and image cues; the command line plays only a
video's sound.

- Each of the show's `video.displays` gets a window, placed by the display
  patch (below). Without one, a display whose `name` matches a monitor's (as
  the system names it, e.g. `\\.\DISPLAY2` on Windows; a part of the name
  will do) fills that monitor; others open as ordinary windows, as
  previews. A show with video cues and no displays (or no stages) gets a
  preview window of a 1920×1080 stage. **Video → Show display windows**
  reopens closed windows.
- Every display window follows the show's clock (the main audio
  interface's), so monitors on different graphics cards keep time with the
  sound alike; there's no clock to steer between them.
- A display window draws its `region` of its stage. Cues are placed as
  cute's format says: `layer` (then later on top), `opacity`, `fit`,
  `position`, `scale`, `rotation`.
- Pictures are HTML video and image elements in the system's web view, so
  formats are the system's: MP4 (H.264, AAC) works everywhere; Linux needs
  GStreamer's plugins.
- The engine stays in charge of timing: a video cue lasts as long as its
  picture (read from the MP4/MOV header; the file needn't have sound), and
  `start`, `end`, `loop` and `play_count` apply to the picture as to the
  sound. The video's sound plays through the mixer like any audio cue; the
  picture is muted and follows the show's clock, which runs on the sound
  device: it's nudged a little faster or slower, or jumps when far off.
  Expect it within a frame or two of the sound once going; a video takes a
  moment to start, which the window learns and allows for.
- Fade cues move pictures: `opacity`, `position`, `scale` and `rotation`,
  over the fade's `duration` with its `curve`. Fading a group moves every
  picture and sound in it. In `relative` mode, opacity, position and
  rotation are added and scale is multiplied. Opacity stays within 0-100.
  A media cue's `fade_in` and `fade_out` take its picture up from black and
  down to black, with the sound. A disarmed picture isn't seen.
- The engine works out each picture's look, as it does each sound's levels,
  so pausing, stopping and overlapping fades work the same for both. While
  a picture moves, its look goes to the display windows every 20 ms, a
  little ahead of time, and the windows draw the frames in between.
- A stop all's fade fades pictures out with the sound.

Not yet: `hold_last_frame` beyond what the engine does
(the picture rests on its last frame until stopped), containers other than
MP4/MOV for silent videos, frame-accurate sync, and preloading only what's
coming (every picture is loaded when the show opens).

### The desktop app

Open a show (or drop it on the window), and run it:

- **Space** GO · **Esc** stop all (twice: at once) · **↑ ↓** move standby ·
  click a cue to stand it by · **Ctrl+O** open · **Ctrl+S** save ·
  **Ctrl+Z** undo · **Ctrl+Shift+Z** / **Ctrl+Y** redo. **Help → Keyboard
  shortcuts…** lists every key, editing keys included.
- The menus: **Show** (open, recent shows, save, reload, close, patch files),
  **Edit** (undo, redo), **Media** (the
  media folder), **Audio** (the device patch and interface), **Video** (the
  display patch, identifying monitors, display windows) and **Help**. Space and Esc keep
  working while a menu is open.
- **Display patch:** **Video → Display patch…** says where each of the
  show's displays shows on this computer: full screen on a monitor, in a
  window, or off. On a monitor a display has no title bar or border, covers
  the taskbar, hides the pointer, and shows nothing but pictures (black
  from the moment it opens; problems go to the main window, not the
  audience's screen). Monitors are listed with their size and place, numbered
  left to right; **Identify** shows each one's number on it for a few
  seconds. Two displays on one monitor, a monitor shaped differently from
  the display's picture (it's fitted, with bars), or a saved monitor that
  isn't connected (the display then shows in a window) are pointed out. A
  saved monitor is found again by where it is and its size, so it survives
  Windows renumbering `\\.\DISPLAYn`, else by name. Changes apply at once,
  even mid-show: windows move. The patch is remembered for each show; if
  the show names a monitor that isn't connected and nothing is saved, the
  dialog opens. **Use the show's names** forgets the saved patch.
- Running cues show elapsed and remaining time; each can be paused or
  stopped. Problems found while loading (missing outputs, cues that aren't
  played yet) show as one amber line over the cue list, the first problem
  and how many there are; click it for the whole list, or × to dismiss it
  until the show is opened again.
- **Panels:** the inspector under the cue list and Running & Log on the
  right keep the size you drag their edge to, whatever they show. The
  arrow button at each panel's top left folds it to a strip, where the
  same button opens it again (the whole Running & Log strip is a button).
  In Running & Log the two scroll apart, with a handle between them; the
  Log folds the same way, and **Clear** empties it.
- **Columns:** right-click the cue list's header to choose its columns
  (Name always shows) or reset them; drag a header's right edge to size a
  column, and Name takes the rest. When the list is too narrow for them it
  scrolls sideways.
- The layout and columns are remembered on this computer, not in the show.
- **Device patch:** a show names the devices it was made for
  (`audio.devices`, each with the `name` its computer gave it); this computer
  may have others. **Audio → Device patch…** chooses the main interface (it
  keeps the show's time) and, for each of the show's devices, whether it
  plays, on which interface (the main one or another), and the interface
  channel its lowest channel lands on (its channels keep their spacing). So
  a show made for channels 3–4 of a Focusrite can play on 1–2 of a laptop's
  speakers, and its lobby device on a USB speaker at the same time. Two
  devices on the same channels of an interface, channels it hasn't got, or
  an interface that isn't connected are shown in the dialog and listed
  before the show. Changes apply to the open show, keeping each list's
  standby cue; they're locked while cues run.
- With no saved patch, each show device whose name matches a connected
  interface's (a part of the name will do) plays on it, the first such being
  the main interface; the others are silent. If none match, the first
  device plays on the interface chosen in **Audio** (System default follows
  the system's choice). If the show names a device that isn't connected, the
  patch dialog opens. The patch is remembered for each show.
- **Patch files:** **Show → Save patch…** saves where the show's sound and
  pictures go (the device patch, and each display's monitor, window or off)
  as a small YAML file, to take to another computer or keep for show day;
  **Show → Load patch…** plays and shows the open show by one (and remembers
  it for the show, like a patch chosen in the dialogs). Interfaces and
  monitors in it are found by name (a part will do), monitors first by
  where they are and their size. Saved beside the show and named like it
  (`hamlet.patch.yaml` for `hamlet.yaml`, which Save suggests), it's used
  whenever the show is opened on a computer where nothing was chosen for
  it, here or by the command line. A file made for another show says so,
  and devices or displays the show hasn't got are left out.
- **Media folder:** if a show's media files aren't beside it, the app asks for
  the folder that holds them (or use **Media → Choose media folder…**). The
  folder stands for the show's `media_dir`, as in cute's editor: a cue's
  `media/door.wav` is found as `door.wav` in it, then as `media/door.wav`,
  then by file name alone; anything not there is looked for beside the
  show. The app remembers the folder for each show.
- **Editing:** the inspector under the cue list shows the standby cue's
  fields in tabs: Basics, then whichever of Fade, Time & Loops, Audio
  Levels, Geometry and Script the cue has (the tab you pick stays picked
  as you move between cues that have it). It's behind an Edit lock (locked at each start): the
  lock button at the right of the inspector's bar (**Locked** / **Editing**)
  or **Edit → Unlock editing** (**Lock editing**) turns it off and on. Unlocked, you can change them, and then
  it stays on the cue you click or move to with ↑ ↓ (a GO doesn't take it
  away). Number, name, notes, armed, pre- and post-wait (seconds, or
  `500ms`, `1:23.5`), continue mode; a wait's duration, a group's mode;
  for media cues the fade in and out, and for audio and video where in the
  file it starts and ends, play count, loop, rate and keep pitch; for
  video and image cues the stage, fit, opacity, position, scale, rotation
  and layer, a video's hold last frame, an image's duration. A field set
  back to its default is taken out of the file. For sound cues the level and the
  sends: which of the show's outputs it plays to, each send's level (dB, or
  `-inf`), and its matrix, a grid of output channels by file channels
  (blank sends nothing), starting from the default. A cue with no sends plays
  to the first output, so the last send can't be turned off: set it to
  `-inf` to silence it. For a fade: its target (any cue), duration, curve,
  mode (to the values, or by them), stopping the target when done, and what
  it fades: level, rate, the sends (each one's level, and its matrix
  crosspoints, the same grid), and for pictures opacity, position, scale
  and rotation. A blank one isn't faded. Fields keep a change on Enter or when you leave them
  (Ctrl+Enter in notes). **In the cue list**, unlocked: double-click a
  cue's number, name, pre- or post-wait, or a wait's or a fade's length to
  type a new one (Enter or clicking away keeps it, Tab keeps it and moves
  to the next cell, Esc leaves it as it was, and stops the show as it
  always does), and click the Continue cell for a menu of continue modes.
  On a row among several selected, a wait, length or continue mode goes to
  all of them (lengths only to waits and fades), as one undo. The **Cue** menu adds a cue after the selected one
  (audio, video and image cues ask for their file; fade, start, stop and
  pause cues act on the selected cue), numbered to fit (after 3, 4 if
  that's free, else 3.5), and **Delete** deletes the selected cue, a group
  with its cues. A cue other cues point at (their target, or a trigger)
  isn't deleted: the message names them. Drag a cue to move it (onto a
  row's top half: before it; bottom half: after it; a group's lower part:
  into it), or **Alt+↑ ↓** (past the next cue; the first or last cue in a
  group goes out of it). **Ctrl+D** duplicates the selected cue, a group
  with its cues: the copies get new ids and numbers after it, and a target
  or trigger inside a copied group points at the copies. **Ctrl+G** puts
  the selected cue in a new group, **Ctrl+Shift+G** replaces a group with
  its cues. **Right-click a cue** for the same: Duplicate, Group, Ungroup
  and Delete, on the cues selected (a cue outside them is chosen first;
  locked, it offers Unlock editing and moves nothing). **Change…** by the file in the Basics tab gives a media cue
  another file (its `source` and `sha256`, about the old file, go).
  **Drop media files** from your file manager, with the lock off and
  nothing running: on the cue list, each becomes an audio, video or image
  cue (by its extension) where it's dropped (a line shows where as you
  drag; elsewhere, the list's end), named after its file and numbered to
  fit, one undo for all; on the inspector, one file becomes the shown
  cue's file (a sound for an audio cue, and so on). A media cue added from
  the Cue menu is named after its file too. A show file dropped anywhere
  opens it.
  **Several cues** can be selected with the lock off: Ctrl-click adds a
  cue or takes it out, Shift-click (or Shift+↑ ↓) selects a range, Ctrl+A
  the whole list. The inspector then shows the tabs they all have and
  the fields they share: a field they differ in reads *Mixed*, and a
  change goes to all of them, as one undo (number, name, file and sends
  stay each cue's own). In any number field, here or with one cue, and in
  the cue list's cells, `+=3` or `-=1.5` changes each cue from its own
  value (a level trim, a longer wait) instead of setting them all, kept
  within what the field allows; a cue with no value there (a fade that
  doesn't fade the level) is left alone. Delete, Move up and
  down, Duplicate and Group act on them all, as one undo: moved cues land
  together in the order they were in, copies go together after the last
  one (pointing at each other's copies), and Group puts them in one new
  group where the first was. Drag one of them to move them all. Deleting
  them is refused only while a cue that isn't among them points at one.
  **Cue lists** have a tab each: with the lock off, **+** (or Cue → New cue
  list) adds an empty one, last, and names it as you type; double-click a
  tab (or Cue → Rename cue list) to rename one, which works while cues run.
  Cue → Delete cue list… deletes the list shown with its cues, after
  asking; not the show's last list, nor one whose cues others point at
  (the message names them). These (but renaming)
  need the lock off and nothing running; the show is reopened on its
  devices with the new cues, standby kept (or moved on to the next cue if
  its own went). A running cue plays on as it
  started; an edit applies from the cue's next start. Edits can be undone
  and redone (also after changing the device patch), and a dot by the show's
  title marks unsaved ones; opening another show, reloading, closing or
  quitting asks to save them first.
- **New show:** **Show → New show…** (or the button on the start screen)
  asks where to save it, writes a blank show (one empty cue list "Main",
  titled after the file) and opens it with editing unlocked, ready for
  cues. Its sounds play on this computer's default output until outputs
  are added in Show setup.
- **Show setup** (Edit → Show setup…) edits the show's own settings, behind
  the same lock: its title and media folder, its **audio outputs** (id,
  name, channels as a count or names) and **audio devices** (id, the
  interface it was made for, and its routes: which device channels an
  output's channels, or one channel, land on), its **stages** (id, name,
  size in pixels) and **displays** (id, the monitor it was made for, the
  stage it shows, and optionally a region of it), each added, moved,
  edited or deleted. Renaming an output carries the cue sends and routes
  that use it along; renaming a stage, the cues and displays on it;
  renaming a device or display carries this computer's patch along.
  An output cues send to isn't deleted (the message names them; its
  routes go with it), and a change that would leave a route or a cue's
  matrix on a channel that's gone is refused; so is deleting a stage cues
  or displays use, or a stage too small for a display's region. Changes
  to anything but the title reopen the show on its devices and displays,
  so they need nothing running; the title can change any time. They're edits like any:
  undone with Ctrl+Z, written by Save.
- **Riding levels:** a running sound cue's **Levels** button (in Running)
  opens faders for its main level and each send level. Moving one changes
  that playback only, live, never the show; it works with the Edit lock on,
  as it's a show control. A ridden level takes over from a fade moving it
  (the fade still moves the rest), and a later fade takes over from the
  ride. Matrix crosspoints stay as the cue has them. **Keep** stores the
  levels ridden (marked in amber) in the cue: an edit like any other, so it
  needs the lock off, is undone with Ctrl+Z and written by Save. Levels a
  fade has moved but nobody rode aren't kept. With a fader focused, Space
  still GOes and ↑ ↓ still move the standby.
- **Saving** writes the show file as cute writes it (`io.dumps`: YAML or
  JSON as it was, every field kept, even ones the player doesn't read;
  comments and layout aren't kept). The file as it was is kept as
  `show.yaml.bak` at the first save of a session. If the file changed on disk
  since it was opened (saved from cute's editor, say), the app asks before
  saving over it, and what was there is kept as the `.bak`. The new file is
  written beside the old and then moved over it, so a crash never leaves
  half a show.
- **Cue shortcuts:** a cue's **Shortcut** (the inspector's Basics, with
  editing unlocked: click it, then press the keys) starts that cue when
  pressed, as a hotkey trigger does in cute: the standby stays where it is,
  and it works with the lock on. It's written in the show as the cue's
  `{type: hotkey, key: shift+t}` trigger (one per cue here; more written in
  the file are kept, and its other triggers too), so it goes with the show,
  is undone with Ctrl+Z and written by Save. The player's own keys are
  refused (Space, Esc, arrows, Delete, Tab, Enter, Ctrl+O, S, Z, Y, D, G,
  A); a key two cues share starts both, with a warning when it's given.
  Keys typed into a field stay in the field. **Shortcuts**, between Running
  and the Log, lists every shortcut in the show (clicking one selects its
  cue; a shared key is marked in amber).
- **Remote control (OSC):** Show → Remote control (OSC)… lets a controller
  on the network (Companion, TouchOSC, a lighting desk) run the show by OSC
  messages over UDP, with QLab's addresses, so one set up for QLab mostly
  works as it is: `/go`, `/stop` (twice: at once), `/hardStop`, `/pause`,
  `/resume`, `/playhead/next` and `/playhead/previous`, `/select/{number}`,
  `/cue/{number}/start` (also stop, pause, resume), and questions:
  `/cue/{number}/name` (also number, type, uniqueID, isRunning; `playhead`
  for the standby cue), `/runningCues`, `/workspaces`, `/version`. A
  `/workspace/{id}/` in front is allowed. GO and standby moves act on the
  list shown. Every message is answered, to the sender, with
  `/reply/{address}` and a JSON string (`status` ok, error or denied, and
  `data`), as QLab answers. It's show control only: nothing edits the show.
  Off until turned on; the port (53000, QLab's, by default) and an optional
  passcode are kept on this computer. With a passcode, a controller sends
  `/connect {passcode}` first, and until then its commands are denied. The
  header shows **OSC :53000** while it listens, and commands received go in
  the Log.

One control thread owns the engine and the sound device, as the command line
does; the window only sends it commands and draws what it reports (about 30
times a second), so a busy window can't disturb the sound.

## Download

Installers for Windows, macOS and Linux are on the
[Releases](https://github.com/will-snavely/cute-player/releases) page;
[CHANGELOG.md](CHANGELOG.md) says what changed in each. The player is in
alpha (0.x): expect changes. The installers aren't signed yet, so Windows
and macOS warn the first time it runs.

## Building

Needs Rust (via [rustup](https://rustup.rs)).

```sh
cargo test                     # unit tests, sample-exact render tests, every conformance case
cargo run -p cute-player-cli -- check show.yaml     # media present? where does it play? anything not played yet?
cargo run -p cute-player-cli -- run show.yaml       # play live: Enter = GO, 'help' for more
cargo run -p cute-player-cli -- render show.yaml out.wav --do "0 go main" --do "12.5 stop_all"   # as patched
cargo run -p cute-player-cli -- devices
```

Fetch media with cute first (`cute media fetch show.yaml`), or point at the
folder holding it: `check`, `run` and `render` take `--media FOLDER`, which
finds files the same way as the app's media folder (above).

`check`, `run` and `render` patch the show's audio devices as the app does:
by the patch file beside the show (`show.patch.yaml`) if there is one, else
each plays on the connected interface of the same name (a part of the name
will do), the first found being the main interface. `check` says where each
will play and what won't be heard. To change that:

```sh
cute-player run show.yaml --patch-file venue.patch.yaml   # a patch file (saved by the app, or below)
cute-player run show.yaml --device "Speakers"             # the main interface
cute-player run show.yaml --patch desk=Focusrite@3        # desk's lowest channel on Focusrite's 3
cute-player run show.yaml --patch desk=@1 --patch lobby=off   # desk on the main interface from 1; lobby silent
cute-player run plain.yaml --patch @3                     # a show with no devices, from channel 3
cute-player check show.yaml --patch lobby=USB --save-patch show.patch.yaml   # save it for next time
```

`--device` and `--patch` change what the patch file says; `--save-patch`
keeps the file's displays as they were.

Devices on other interfaces play there at the same time, kept in time with
the main one; `status` (while running) shows how far apart they are.

`render` writes what each interface would play: `out.wav` for the main one
and `out-NAME.wav` for each other, all in step. Interfaces the patch names
needn't be connected (each gets as many channels as the show sends it), so
a show can be rendered for the venue's patch anywhere; `--channels` sets
the main interface's (by default its own, or 2).

The desktop app also needs Node.js:

```sh
cd app && npm install
npm run tauri dev       # run it, reloading the page as it changes
npm run tauri build     # an installer for this system, in target/release/bundle
```

Plain `cargo` commands at the top level skip the app (it needs the system
webview's headers); `cargo build -p cute-player-app` builds it after
`npm run build`.

On Linux, audio and the desktop app also need system packages:

```sh
sudo apt install pkg-config libasound2-dev \
  libwebkit2gtk-4.1-dev libssl-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev
```

**Windows, built from WSL or Linux:** `sudo apt install mingw-w64`, then
`scripts/build-windows.sh /mnt/c/Users/<you>/cute-player` builds a
self-contained `cute-player.exe` (only system DLLs) and copies it there. It
plays through WASAPI, so this is the way to test on real Windows audio.

**WSL:** sound goes to Windows through WSLg's PulseAudio server. Install
the ALSA plugin for it and make it the default:

```sh
sudo apt install libasound2-plugins
printf 'pcm.!default { type pulse }\nctl.!default { type pulse }\n' > ~/.asoundrc
```

WSL audio is good for trying shows, not for timing or device tests; use a
native build for those.

## How it relates to cute

cute (Python) defines the show format, validates it, exports to other
tools, and defines what running a show means (RUNTIME.md), with a
reference engine and conformance cases. This player implements the same
rules. When cute's spec changes, run `scripts/sync-conformance.sh` and
make the engine pass the new cases.

## License

MIT. See [LICENSE](LICENSE).

Working on it, versions and releases: see [RELEASING.md](RELEASING.md).
