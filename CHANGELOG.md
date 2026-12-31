# Changelog

What changed in each release of cute-player. Versions follow
[semantic versioning](https://semver.org): while it is 0.x the player is in
alpha, and any release may change how things work.

Add a line under **Unreleased** with each change worth telling a user about;
a release turns that section into its version's notes (see RELEASING.md).

## [Unreleased]

### Added
- Cue shortcuts: give a cue a key in the inspector (click Shortcut, press
  the keys); pressing it starts the cue, even locked, without moving the
  standby. Saved in the show as the cue's hotkey trigger. A Shortcuts panel
  in the right pane lists them all.
- Right-click a cue (or a group) to duplicate, group, ungroup or delete
  it, or the cues selected with it.
- With several cues selected, the inspector shows the fields they share
  (differing ones read Mixed) and changes them all at once, as one undo.
- Type `+=3` or `-=3` in a number field, or a cue list cell, to change
  each cue from its own value: trim levels, lengthen waits.
- Remote control over OSC (Show → Remote control): run the show from
  Companion, TouchOSC or a desk with QLab's addresses (`/go`, `/stop`,
  `/playhead/next`, `/cue/12/start`...), with an optional passcode. Every
  message is answered with `/reply/...`, as QLab does. Off until turned on.
### Fixed
- A value a field refuses no longer shows its message twice (on Enter,
  and again on leaving the field).

## [0.4.0] - 2026-12-31

### Added
- Resize the inspector and Running & Log by dragging their edges, and fold
  either to a strip. The layout is remembered on this computer.
- Help → Keyboard shortcuts… lists every key the player answers.
- Choose the cue list's columns (right-click the header) and size them by
  dragging their edges; remembered on this computer.
- Running and the Log scroll apart, with a handle between them; the Log
  folds, and its Clear button empties it.
- Edit in the cue list (unlocked): double-click a cue's number, name, pre-
  or post-wait, or a wait's or fade's length to type it; the Continue cell
  is a menu. On one of several selected cues, a wait, length or continue
  mode changes them all, as one undo.
- Drop sound, video and picture files on the cue list (unlocked) to add a
  cue for each where they land, or one on the inspector to change the
  cue's file.

### Changed
- A media cue you add is named after its file.
- The inspector keeps one height, whatever cue it shows (or none), so the
  cue list no longer jumps; its header and tabs stay put while the fields
  scroll.
- The Edit lock is one button in the inspector's bar that locks as well as
  unlocks (Locked / Editing), always in the same place; the Edit menu item
  reads Unlock editing or Lock editing to match.
- Problems before the show are one amber line (the first problem and how
  many) that opens to the list, instead of a box pushing the cue list down.
- The key hints beside Stop all are gone (see Help → Keyboard shortcuts).

### Fixed
- After the last cue, the GO button showed the first cue as standing by
  while GO did nothing. It now says end of list; ↓ (or clicking a cue)
  stands a cue by again, and ↑ steps back to the last cue.

## [0.3.0] - 2026-12-30

### Added
- Several cues can be selected at once while editing (Ctrl-click,
  Shift-click, Shift+↑ ↓, Ctrl+A): delete, move (keys or drag),
  duplicate and group them together, as one undo.
- Cue lists can be added, renamed and deleted: a **+** tab and
  double-click to rename (the list tabs now always show), or the Cue menu.
  Deleting a list takes its cues (undo brings them back); the last list,
  or one whose cues others point at, isn't deleted.
- **Show → New show…** makes a blank show (one empty cue list, titled
  after the file) and opens it with editing unlocked, ready to add cues.

### Changed
- Long sounds (over 30 seconds) stream from disk as they play instead of
  being decoded into memory whole: shows with long music or show tracks
  load faster and use far less memory. Their first seconds are still in
  memory, so a GO starts at once. Rendering still decodes everything.
  The limit can be changed on each computer: Audio ▸ Stream sounds longer
  than (10 s to 5 min, or never), or `cute-player run --stream-over`.
- The macOS app is built on its own, so a slow Mac build no longer holds up
  a release (0.2.0 came out without one).

### Fixed
- With several cue lists, a cue added while another list's cue was still
  selected went into that other list; it now goes in the list shown.

## [0.2.0] - 2026-12-29

### Added
- Move cues by dragging them, into and out of groups, or with Alt+↑ ↓
  (also in the Cue menu).
- Duplicate a cue or a group (Ctrl+D): the copies get new numbers, and
  targets and triggers inside a copied group point at the copies.
- Group a cue (Ctrl+G) and ungroup a group (Ctrl+Shift+G).
- Change a media cue's file from the inspector's Basics tab.
- Show setup (Edit menu): edit the show's title, media folder, audio
  outputs, audio devices with their routes, stages, and displays with
  their regions. Renaming an output or stage updates the cues that use
  it; one in use can't be deleted.
- Keep pitch works: a cue played at another rate (or fading its rate)
  keeps its pitch, as cute's `preserve_pitch` asks (on unless turned off).

### Changed
- The window is dark while the app starts, not white.
- Better resampling: sounds at another sample rate than the device, or
  played at another rate, are interpolated with a windowed sinc instead of
  a straight line, so they keep their top end and don't alias when sped up.

## [0.1.0] - 2026-12-28

The first alpha. Reads cute show files (format version 1).

### Running shows
- A cue engine that follows cute's runtime spec and passes all of cute's
  conformance cases: GO, standby, waits, continue modes, groups, triggers,
  start, stop, pause and fade cues.
- Audio: decoding, a sample-exact real-time mixer, levels, sends and
  channel matrices, audio fades.
- Several audio interfaces at once, the others kept in time with the main
  one. A device patch maps the show's devices onto the interfaces at hand,
  saved in a patch file beside the show.
- Video and image cues in display windows, each display placed on a
  monitor, in a window, or off. Picture fades: opacity, position, scale and
  rotation.
- Script cues (Luau), run in a sandbox.

### The desktop app
- Open a show and the folder holding its media; menus for the show, media,
  audio devices and video displays.
- Ride a running cue's main and send levels live, and Keep them in the cue.
- Edit cues behind an Edit lock, in an inspector with tabs (Basics, Fade,
  Time & Loops, Audio Levels, Geometry, Script): numbers, names, notes,
  waits, continue modes, levels and sends, fades, playback and picture
  fields.
- Add and delete cues (while the show is stopped).
- Undo, redo, and save back to the show file in cute's format.

### Command line
- `cute-player check`, `run`, `render` and `devices`, with the same device
  patch as the app.

[Unreleased]: https://github.com/will-snavely/cute-player/compare/v0.4.0...HEAD
[0.4.0]: https://github.com/will-snavely/cute-player/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/will-snavely/cute-player/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/will-snavely/cute-player/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/will-snavely/cute-player/releases/tag/v0.1.0
