// The native side's commands and events (src-tauri/src/main.rs, control.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Continue = "none" | "auto_continue" | "auto_follow";

export interface CueRow {
  id: string;
  number: string;
  name: string;
  kind: string;
  depth: number;
  armed: boolean;
  pre_wait: number;
  post_wait: number;
  continue: Continue;
  duration: number | null;
  target: string | null;
  /** Its keyboard shortcuts as cute names them (`shift+t`); the first is the one edited. */
  hotkeys: string[];
}

export interface CueListView {
  id: string;
  name: string;
  cues: CueRow[];
}

export interface ShowView {
  title: string;
  path: string;
  /** The chosen media folder; null when the media is beside the show. */
  media_folder: string | null;
  /** The main interface. */
  device: string;
  rate: number;
  channels: number;
  /** Every interface it plays on, the main one first. */
  interfaces: InterfaceView[];
  patch: PatchView;
  /** Video displays (windows) the show has; 0 when it has no pictures. */
  displays: number;
  lists: CueListView[];
  warnings: string[];
  /** Problems placing the display windows; placing them again replaces these. */
  display_warnings: string[];
  /** Edited since it was opened or last saved. */
  changed: boolean;
  can_undo: boolean;
  can_redo: boolean;
}

/** dB, or "-inf" for silence. */
export type Level = number | "-inf";

/** A change to one cue (cute_engine::edit). */
export type EditRequest =
  /** Set a field (`path` into the cue: ["pre_wait"], ["fade", "duration"]...); null removes it. */
  | { kind: "field"; cue: string; path: string[]; value: unknown }
  /** The same field on several cues at once (one undo). */
  | { kind: "field_all"; cues: string[]; path: string[]; value: unknown }
  | { kind: "field_each"; path: string[]; values: { cue: string; value: unknown }[] }
  /** Set a cue's keyboard shortcut (its first hotkey trigger); null removes it. */
  | { kind: "hotkey"; cue: string; key: string | null }
  /** Set one of a cue's sends; null removes it. `matrix`: output channel -> [file channel, level][]. */
  | { kind: "send"; cue: string; output: string; send: Send | null }
  /** Set all of a cue's sends, in order (one undo); [] plays it to the show's first output. */
  | { kind: "sends"; cue: string; sends: (Send & { output: string })[] };

/** Output channel -> [file channel from 1, level][]; a channel left out gets nothing. */
export type Matrix = [string, [number, Level][]][];

/** A send: its level, and a matrix (null: the default one). */
export interface Send {
  level: Level;
  matrix: Matrix | null;
}

/** A cue's fields as the inspector shows them (from the show as edited). */
export interface CueDetail {
  id: string;
  kind: string;
  number: string;
  name: string;
  notes: string;
  armed: boolean;
  pre_wait: number;
  post_wait: number;
  continue: Continue;
  target: string | null;
  hotkeys: string[];
  /** For cues with sound (audio, video). */
  sound: SoundDetail | null;
  fade: FadeDetail | null;
  /** A script cue's code, read-only here (scripts are edited in cute's editor). */
  code: string | null;
  /** A wait cue's duration. */
  wait: number | null;
  group_mode: GroupMode | null;
  /** Cues with a media file (audio, video, image). */
  media: MediaDetail | null;
  /** How audio and video cues play their file. */
  playback: PlaybackDetail | null;
  /** How video and image cues look. */
  picture: PictureDetail | null;
}

export type GroupMode = "timeline" | "start_first" | "start_first_and_enter" | "start_random" | "playlist";
export type Fit = "fit" | "fill" | "stretch" | "none";

export interface MediaDetail {
  /** null: from a source, such as a Drive file. */
  file: string | null;
  fade_in: number;
  fade_out: number;
}

export interface PlaybackDetail {
  start: number;
  /** null: the file's end. */
  end: number | null;
  play_count: number;
  loop: boolean;
  rate: number;
  preserve_pitch: boolean;
  /** The file's length in seconds, when it's loaded. */
  length: number | null;
}

export interface PictureDetail {
  /** null: the first stage. */
  stage: string | null;
  stages: { id: string; name: string }[];
  /** null: the player's choice. */
  layer: number | null;
  opacity: number;
  fit: Fit;
  position: [number, number];
  scale: [number, number];
  rotation: number;
  /** A video's: keep its last frame up when it ends. */
  hold_last_frame: boolean;
  /** An image's: seconds it shows (null: until stopped). */
  duration: number | null;
}

/** A fade cue's fields; a target that's null isn't faded. */
export interface FadeDetail {
  duration: number;
  curve: "s_curve" | "linear";
  /** By these values (levels added, scale multiplied), not to them. */
  relative: boolean;
  level: Level | null;
  rate: number | null;
  opacity: number | null;
  position: [number, number] | null;
  scale: [number, number] | null;
  rotation: number | null;
  stop_target_when_done: boolean;
  /** The sends it fades, in order. */
  sends: (Send & { output: string })[];
  outputs: OutputDetail[];
  /** The target's file channels, when known. */
  file_channels: number | null;
  target_sound: boolean;
  target_picture: boolean;
}

export interface SoundDetail {
  level: Level;
  /** The file's channels, when known. */
  file_channels: number | null;
  /** As written, in order. Empty: the show's first output at 0 dB, default matrix. */
  sends: (Send & { output: string })[];
  outputs: OutputDetail[];
}

export interface OutputDetail {
  id: string;
  name: string;
  channels: string[];
  /** What a send with no matrix does with this file (when its channels are known). */
  default_matrix: Matrix | null;
}

/** The show after an edit, undo, redo or save. */
/** Where a moved cue goes: just before or after a cue (at its level), or last in a group. */
export type Spot = { before: string } | { after: string } | { into: string };

export interface EditView {
  title: string;
  lists: CueListView[];
  changed: boolean;
  can_undo: boolean;
  can_redo: boolean;
  /** The cue just added (add_cue), to select. */
  added?: string | null;
  /** All the cues just made, when several were (duplicated), to select. */
  added_all?: string[];
  /** The cue list just added (add_list), to show. */
  added_list?: string | null;
  /** The show as reopened, when the edit reopened it (a setup change): its interfaces, patch, warnings. */
  reopened?: ShowView | null;
  /** Displays renamed, [old, new]: their saved places move with them. */
  display_renames?: [string, string][];
}

/** Which of the show's setup lists. */
export type PartName = "output" | "device" | "stage" | "display";

/** A change to the show's setup (cute_engine::setup). */
export type SetupRequest =
  /** The show's title or media folder; null removes it. */
  | { kind: "setting"; name: "title" | "media_dir"; value: unknown }
  /** Add an output or device (its mapping, id included), last. */
  | { kind: "add"; part: PartName; item: Record<string, unknown> }
  /** Set (null: remove) a field; ["id"] renames it, and cue sends and routes follow. */
  | { kind: "field"; part: PartName; id: string; path: string[]; value: unknown }
  /** Refused for an output cues send to. */
  | { kind: "delete"; part: PartName; id: string }
  | { kind: "move"; part: PartName; id: string; up: boolean };

export interface SetupDetail {
  title: string;
  /** As written; null: media beside the show. */
  media_dir: string | null;
  outputs: OutputSetup[];
  devices: DeviceSetup[];
  stages: StageSetup[];
  displays: DisplaySetup[];
}

export interface StageSetup {
  id: string;
  name: string;
  width: number;
  height: number;
  /** The cues on it by name, and the displays that show it. */
  users: string[];
}

export interface DisplaySetup {
  id: string;
  /** The monitor it was made for. */
  name: string;
  stage: string;
  /** [x, y, width, height]; null: the whole stage. */
  region: [number, number, number, number] | null;
}

export interface OutputSetup {
  id: string;
  name: string;
  channels: string[];
  /** Channels written as names (else as a count). */
  named: boolean;
  /** The cues that send to it. */
  senders: string[];
}

export interface DeviceSetup {
  id: string;
  name: string;
  /** Output ("mains") or output channel ("mains.L") -> device channels, from 1. */
  routes: [string, number[]][];
}

/** Why the show wasn't saved (save_show's error). */
export type SaveProblem =
  /** Changed on disk since it was opened: save with overwrite (what's there is kept as `backup`). */
  | { kind: "changed_on_disk"; message: string; backup: string }
  | { kind: "failed"; message: string };

export interface InterfaceView {
  name: string;
  rate: number;
  channels: number;
}

/** How one of the show's audio devices plays. */
export interface SlotPatch {
  play: boolean;
  /** The interface channel the device's lowest routed channel lands on (null: where the show puts it). */
  first_channel: number | null;
  /** Another interface to play on; null or absent: the main one. */
  device?: string | null;
}

/** Where the show's audio devices play on this machine. */
export interface Patch {
  /** The main interface (its clock is the show's); null: the system default. */
  device: string | null;
  /** Show device id ("" when the show names none) -> how it plays. */
  slots: Record<string, SlotPatch>;
}

export interface SlotView {
  play: boolean;
  /** Where its lowest channel lands on the interface. */
  first_channel: number;
  /** The lowest channel its routes use, as the show writes them. */
  lowest: number;
  /** The show's device id; "" when the show names no devices. */
  id: string;
  /** Its name in the show: the device it was made for. */
  name: string;
  /** Whether a device by that name is connected here. */
  connected: boolean;
  /** How many channels its routes span. */
  needs: number;
  /** The interface it plays on, if not the main one. */
  device: string | null;
}

export interface PatchView {
  device: string | null;
  how: "saved" | "matched" | "default";
  slots: SlotView[];
}

export interface Run {
  cue: string;
  list: string;
  paused: boolean;
  acting: boolean;
  stopping: boolean;
  /** Seconds into the action: negative during the pre-wait. */
  elapsed: number;
  duration: number | null;
  /** A sounding cue's main level and send levels now, to ride (empty otherwise). */
  levels: LiveLevel[];
}

/** One of a running cue's levels, as it is now. */
export interface LiveLevel {
  /** "level" or "outputs.{output}.level": what `ride` takes. */
  key: string;
  /** The output, for a send level. */
  output: string | null;
  db: Level;
  /** Ridden, and not taken over by a fade since: what Keep stores. */
  ridden: boolean;
}

/** Another interface, kept in time with the main one. */
export interface Follower {
  name: string;
  /** Milliseconds ahead of the main interface, as heard (null: not measured yet). */
  gap_ms: number | null;
  /** Its speed trim, parts per million. */
  trim_ppm: number;
  jumps: number;
}

export interface Status {
  now: number;
  playheads: [string, string | null][];
  running: Run[];
  followers: Follower[];
}

export interface CueEvent {
  at: number;
  cue: string | null;
  list: string | null;
  kind: "start" | "action" | "end" | "stopped" | "paused" | "resumed" | "playhead" | "log" | "error";
  /** A script's log output, or its error message (naming the cue and line). */
  text: string | null;
}

export interface Device {
  name: string;
  channels: number;
  rate: number;
  default: boolean;
}

/** A monitor's name and place on the desktop (physical pixels). */
export interface MonitorRef {
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A connected monitor, numbered left to right as Identify shows them. */
export interface MonitorInfo extends MonitorRef {
  number: number;
  primary: boolean;
  scale: number;
}

/** Where a video display shows. */
export type Placement = { show: "monitor"; monitor: MonitorRef } | { show: "window" } | { show: "off" };

/** Display id -> where it shows; displays not here are placed by the show's monitor names. */
export interface DisplayPatch {
  displays: Record<string, Placement>;
}

export interface DisplaySlotView {
  id: string;
  /** The monitor the show names for it ("" for none). */
  name: string;
  named_connected: boolean;
  stage: string;
  /** The size of the part of the stage it shows. */
  width: number;
  height: number;
  show: "monitor" | "window" | "off";
  /** Index into the view's monitors. */
  monitor: number | null;
  /** The saved monitor it should be on, when that isn't connected. */
  missing: MonitorRef | null;
}

export interface DisplayPatchView {
  /** Whether a patch is saved for the show (else its monitor names decide). */
  saved: boolean;
  monitors: MonitorInfo[];
  displays: DisplaySlotView[];
}

/** A patch file (show.patch.yaml): where a show's sound and pictures go. */
export interface PatchFileView {
  path: string;
  /** The show it was made for (its title; "" if it doesn't say). */
  show: string;
  /** null: it doesn't say where the sound plays. */
  audio: Patch | null;
  /** null: it doesn't say where the pictures show. */
  displays: DisplayPatch | null;
}

/** A patch as a file may write it (fields left out), as the app uses it. */
function filledIn(patch: Patch): Patch {
  const slots: Record<string, SlotPatch> = {};
  for (const [id, s] of Object.entries(patch.slots ?? {})) {
    slots[id] = { play: s.play ?? true, first_channel: s.first_channel ?? null, device: s.device ?? null };
  }
  return { device: patch.device ?? null, slots };
}

/** Why a show didn't open (open_show's error). */
export type OpenError =
  | { kind: "missing_media"; message: string; missing: string[]; folder: string | null }
  | { kind: "failed"; message: string };

/** Any command error as text. */
export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}

export const player = {
  /** `patch`: the one saved for this show, if any; else the show's device names are
   * matched, or `fallbackDevice` plays. `displayPatch`: likewise for its video displays.
   * `streamOver`: sounds longer than this many seconds stream from disk (null: none do). */
  open: (
    path: string,
    mediaFolder: string | null,
    patch: Patch | null,
    fallbackDevice: string | null,
    displayPatch: DisplayPatch | null,
    streamOver: number | null,
  ) =>
    invoke<ShowView>("open_show", { path, mediaFolder, patch, fallbackDevice, displayPatch, streamOver }),
  setPatch: (patch: Patch) => invoke<ShowView>("set_patch", { patch }),
  /** Running cues play on as they started; an edit applies from a cue's next start. */
  edit: (edit: EditRequest) => invoke<EditView>("edit_cue", { edit }),
  cueDetail: (cue: string) => invoke<CueDetail>("cue_detail", { cue }),
  /** Add a cue after `after` (or at the end of `list`); `file` for audio, video and image cues.
   * Not while cues run. The view's `added` is the new cue. */
  addCue: (list: string, after: string | null, kind: string, file: string | null) =>
    invoke<EditView>("add_cue", { list, after, kind, file }),
  /** Add a media cue for each file, in order, at a spot in `list` (at its end if null),
   * numbered to fit; one undo. Not while cues run. The view's `added_all` are the new cues. */
  addFiles: (list: string, to: Spot | null, files: { kind: string; path: string }[]) =>
    invoke<EditView>("add_files", { list, to, files }),
  // The cue commands below take the cues selected, one or several (each a group with its
  // cues; one undo for all). Not while cues run.
  /** Delete cues; refused while cues not among them point at them. */
  deleteCues: (cues: string[]) => invoke<EditView>("delete_cues", { cues }),
  /** Write a new blank show at path (titled after the file), to open next. */
  newShow: (path: string) => invoke<void>("new_show", { path }),
  /** Add an empty cue list, last, named "List N" (the view's added_list). Not while cues run. */
  addList: () => invoke<EditView>("add_list"),
  /** Name a cue list (blank: no name). */
  renameList: (list: string, name: string) => invoke<EditView>("rename_list", { list, name }),
  /** Delete a cue list with its cues; refused for the last list, while cues elsewhere
   * point at its cues, or while cues run. */
  deleteList: (list: string) => invoke<EditView>("delete_list", { list }),
  /** Move cues together, in their order: just before or after a cue, or last in a group.
   * Onto one of them, the others gather round it. */
  moveCues: (cues: string[], to: Spot) => invoke<EditView>("move_cues", { cues, to }),
  /** Move Up (or Down): the cues together, past the next cue, or out of a group. */
  nudgeCues: (cues: string[], up: boolean) => invoke<EditView>("nudge_cues", { cues, up }),
  /** Put cues in one new group, where the first was (the view's `added`). */
  groupCues: (cues: string[]) => invoke<EditView>("group_cues", { cues }),
  /** Replace groups with their cues. */
  ungroupCues: (cues: string[]) => invoke<EditView>("ungroup_cues", { cues }),
  /** Copy cues together just after the last of them (the view's `added_all`). */
  duplicateCues: (cues: string[]) => invoke<EditView>("duplicate_cues", { cues }),
  /** Give a media cue another file (a path as picked). */
  changeFile: (cue: string, file: string) => invoke<EditView>("change_file", { cue, file }),
  /** Change the show's setup. A change to its audio or media folder reopens it: not while cues run. */
  editSetup: (edit: SetupRequest) => invoke<EditView>("edit_setup", { edit }),
  setupDetail: () => invoke<SetupDetail>("setup_detail"),
  undo: () => invoke<EditView>("undo_edit"),
  redo: () => invoke<EditView>("redo_edit"),
  /** Write the show file; `overwrite` even if it changed on disk. Fails with a SaveProblem. */
  save: (overwrite: boolean) => invoke<EditView>("save_show", { overwrite }),
  initial: () => invoke<string | null>("initial_show"),
  close: () => invoke<void>("close_show"),
  devices: () => invoke<Device[]>("devices"),
  go: (list?: string) => invoke<void>("go", { list: list ?? null }),
  start: (cue: string) => invoke<void>("start", { cue }),
  stop: (cue: string) => invoke<void>("stop", { cue }),
  stopAll: () => invoke<void>("stop_all"),
  pause: (cue: string) => invoke<void>("pause", { cue }),
  resume: (cue: string) => invoke<void>("resume", { cue }),
  standby: (list: string, cue: string | null) => invoke<void>("standby", { list, cue }),
  /** A key pressed (as cute names it): starts the cues it's the shortcut of. */
  pressKey: (key: string) => invoke<void>("press_key", { key }),
  /** Ride a running cue's level live: this playback only, not the show. */
  ride: (cue: string, key: string, db: Level) =>
    invoke<void>("ride", { cue, key, db: db === "-inf" ? null : db }),
  /** Store the levels ridden on a running cue in the cue: an edit like any. */
  keepLevels: (cue: string) => invoke<EditView>("keep_levels", { cue }),
  displayPatch: () => invoke<DisplayPatchView>("display_patch"),
  /** null: place displays by the show's monitor names. */
  setDisplayPatch: (patch: DisplayPatch | null) =>
    invoke<{ view: DisplayPatchView; warnings: string[] }>("set_display_patch", { patch }),
  identifyMonitors: () => invoke<void>("identify_monitors"),
  /** Reopen closed video display windows; returns warnings. */
  showDisplays: () => invoke<string[]>("show_displays"),
  readPatchFile: async (path: string) => {
    const file = await invoke<PatchFileView>("read_patch_file", { path });
    return { ...file, audio: file.audio && filledIn(file.audio) };
  },
  /** The patch file beside a show (show.patch.yaml), if there is one. */
  patchBeside: (show: string) => invoke<string | null>("patch_beside", { show }),
  /** Where to suggest saving a show's patch: beside it, named like it. */
  patchFileFor: (show: string) => invoke<string>("patch_file_for", { show }),
  /** Save the open show's patch: `audio`, and where its displays show now. */
  savePatchFile: (path: string, title: string, audio: Patch) =>
    invoke<void>("save_patch_file", { path, title, audio }),
  /** Listen for remote control over OSC, or stop (settings kept per computer). */
  setOsc: (settings: OscSettings) => invoke<OscStatus>("set_osc", { settings }),
  /** The cue list shown: remote GO and standby moves act on it. */
  showList: (list: string) => invoke<void>("show_list", { list }),
};

/** Remote control (OSC) settings, kept on this computer. */
export interface OscSettings {
  enabled: boolean;
  port: number;
  /** Blank: anyone on the network may control the show. */
  passcode: string;
}

export interface OscStatus {
  listening: boolean;
  port: number;
  /** Why it isn't listening (the port in use...). */
  error: string | null;
  /** This computer's address on the network, to send to. */
  address: string | null;
}

/** Each remote command received, as a line for the log. */
export function onOsc(f: (line: string) => void): Promise<UnlistenFn> {
  return listen<string>("osc", (e) => f(e.payload));
}

export function onStatus(f: (s: Status) => void): Promise<UnlistenFn> {
  return listen<Status>("status", (e) => f(e.payload));
}

export function onCueEvent(f: (e: CueEvent) => void): Promise<UnlistenFn> {
  return listen<CueEvent>("cue-event", (e) => f(e.payload));
}

export function onError(f: (message: string) => void): Promise<UnlistenFn> {
  return listen<string>("player-error", (e) => f(e.payload));
}
