import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { message, open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  errorText,
  onCueEvent,
  onError,
  onOsc,
  onStatus,
  player,
  type CueDetail,
  type CueRow,
  type Device,
  type DisplayPatch,
  type DisplayPatchView,
  type EditRequest,
  type EditView,
  type OpenError,
  type OscSettings,
  type OscStatus,
  type Patch,
  type PatchFileView,
  type Run,
  type SaveProblem,
  type ShowView,
  type Spot,
  type Status,
} from "./api";
import { CellEditor, Change, ContinueSelect, NotAChange, cellField, editableColumn, sharedColumn } from "./CueCells";
import { KEEP } from "./Several";
import { ColumnHandle, ColumnsMenu, MARK_WIDTH, useColumns, type ColumnId } from "./Columns";
import { CueMenu, type CueMenuItem } from "./CueMenu";
import { DisplayPatchDialog } from "./DisplayPatchDialog";
import { Inspector } from "./Inspector";
import { keyCapture, keyLabel, keyName, playerKey } from "./keys";
import { Levels } from "./Levels";
import { Menu, MenuBar, MenuItem, MenuNote, MenuSeparator } from "./Menu";
import { Chevron, LockToggle, MIN_BOTTOM, MIN_LOG, MIN_SIDE, PanelToggle, Splitter, useLayout } from "./Panels";
import { PatchDialog } from "./PatchDialog";
import { OSC_DEFAULTS, OscDialog } from "./OscDialog";
import { ShortcutsDialog } from "./ShortcutsDialog";
import { ShowSetupDialog } from "./ShowSetupDialog";

const FOLDERS_KEY = "cute-player.media-folders";
const DEVICE_KEY = "cute-player.device";
const RECENT_KEY = "cute-player.recent";
const PATCHES_KEY = "cute-player.patches";
const DISPLAY_PATCHES_KEY = "cute-player.display-patches";
const STREAM_KEY = "cute-player.stream-over";
/** Remote control (OSC) settings: this computer's, not the show's. */
const OSC_KEY = "cute-player.osc";

function savedOsc(): OscSettings {
  try {
    return { ...OSC_DEFAULTS, ...(JSON.parse(localStorage.getItem(OSC_KEY) ?? "{}") as Partial<OscSettings>) };
  } catch {
    return OSC_DEFAULTS;
  }
}

/** Sounds longer than this many seconds stream from disk; null: none do. */
const STREAM_CHOICES: [number | null, string][] = [
  [10, "10 seconds"],
  [30, "30 seconds"],
  [60, "1 minute"],
  [300, "5 minutes"],
  [null, "Never: all in memory"],
];

/** The streaming limit saved on this computer (30 s if none). */
function savedStreamOver(): number | null {
  const saved = localStorage.getItem(STREAM_KEY);
  if (saved === null) return 30;
  if (saved === "never") return null;
  const n = Number(saved);
  return Number.isFinite(n) && n >= 0 ? n : 30;
}

/** Show file -> the display patch saved for it on this computer. */
function savedDisplayPatches(): Record<string, DisplayPatch> {
  try {
    return JSON.parse(localStorage.getItem(DISPLAY_PATCHES_KEY) ?? "{}") as Record<string, DisplayPatch>;
  } catch {
    return {};
  }
}

/** null forgets it. */
function saveDisplayPatch(show: string, patch: DisplayPatch | null) {
  const all = savedDisplayPatches();
  if (patch) all[show] = patch;
  else delete all[show];
  localStorage.setItem(DISPLAY_PATCHES_KEY, JSON.stringify(all));
}

/** Show file -> the device patch saved for it on this computer. */
function savedPatches(): Record<string, Patch> {
  try {
    return JSON.parse(localStorage.getItem(PATCHES_KEY) ?? "{}") as Record<string, Patch>;
  } catch {
    return {};
  }
}

function savePatch(show: string, patch: Patch) {
  localStorage.setItem(PATCHES_KEY, JSON.stringify({ ...savedPatches(), [show]: patch }));
}
/** The open show's device patch, as a patch to save or change. */
function patchOf(show: ShowView): Patch {
  return {
    device: show.patch.device,
    slots: Object.fromEntries(
      show.patch.slots.map((s) => [s.id, { play: s.play, first_channel: s.first_channel, device: s.device }]),
    ),
  };
}

const PATCH_FILTERS = [{ name: "cute-player patch", extensions: ["yaml", "yml"] }];
const RECENT_MAX = 6;

/** Shows opened lately, newest first. */
function recentShows(): string[] {
  try {
    const list = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]") as unknown;
    return Array.isArray(list) ? list.filter((p): p is string => typeof p === "string") : [];
  } catch {
    return [];
  }
}

function rememberRecent(path: string): string[] {
  const list = [path, ...recentShows().filter((p) => p !== path)].slice(0, RECENT_MAX);
  localStorage.setItem(RECENT_KEY, JSON.stringify(list));
  return list;
}

/** Show file -> the media folder last used with it. */
function mediaFolders(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(FOLDERS_KEY) ?? "{}") as Record<string, string>;
  } catch {
    return {};
  }
}

function rememberMediaFolder(show: string, folder: string | null) {
  const all = mediaFolders();
  if (folder) all[show] = folder;
  else delete all[show];
  localStorage.setItem(FOLDERS_KEY, JSON.stringify(all));
}

function folderOf(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return i > 0 ? path.slice(0, i) : path;
}

function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

/** m:ss.t, or h:mm:ss.t past an hour. */
export function clock(seconds: number): string {
  const sign = seconds < 0 ? "-" : "";
  const t = Math.abs(seconds);
  const tenths = Math.floor(t * 10) % 10;
  const s = Math.floor(t) % 60;
  const m = Math.floor(t / 60) % 60;
  const h = Math.floor(t / 3600);
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${sign}${h}:${String(m).padStart(2, "0")}:${ss}.${tenths}` : `${sign}${m}:${ss}.${tenths}`;
}

/** A cue in a sentence, as the engine's messages name one: cue 3 "Door". */
function cueWords(cue: CueRow | undefined, id: string): string {
  if (!cue) return id;
  const number = cue.number ? `cue ${cue.number}` : `${cue.kind} cue`;
  return cue.name ? `${number} "${cue.name}"` : number;
}

function label(cue: CueRow | undefined, id: string): string {
  if (!cue) return id;
  if (cue.number && cue.name) return `${cue.number}  ${cue.name}`;
  return cue.name || (cue.number ? `cue ${cue.number}` : `${cue.kind} ${cue.id}`);
}

const CONTINUE: Record<string, string> = { none: "", auto_continue: "→ continue", auto_follow: "↓ follow" };

interface Notice {
  id: number;
  text: string;
}

export default function App() {
  const [show, setShow] = useState<ShowView | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  /** The show time last reported, for log lines that come between statuses. */
  const statusTime = useRef(0);
  const [listId, setListId] = useState<string | null>(null);
  const [opening, setOpening] = useState<string | null>(null);
  const [notices, setNotices] = useState<Notice[]>([]);
  const [log, setLog] = useState<string[]>([]);
  const [showWarnings, setShowWarnings] = useState(true);
  /** The warnings banner opened to its list (it starts as one line for each show). */
  const [warningsOpen, setWarningsOpen] = useState(false);
  const [layout, changeLayout] = useLayout();
  const bottomRef = useRef<HTMLDivElement>(null);
  const sideRef = useRef<HTMLElement>(null);
  const logRef = useRef<HTMLDivElement>(null);
  const columns = useColumns();
  /** Where the cue list header was right-clicked: the columns menu, while it's open. */
  const [columnsMenu, setColumnsMenu] = useState<{ x: number; y: number } | null>(null);
  const closeColumnsMenu = useCallback(() => setColumnsMenu(null), []);
  /** The right-click menu on a cue, where it was opened. */
  const [cueMenu, setCueMenu] = useState<{ x: number; y: number; cue: string } | null>(null);
  const closeCueMenu = useCallback(() => setCueMenu(null), []);
  const [missing, setMissing] = useState<{ path: string; error: Extract<OpenError, { kind: "missing_media" }> } | null>(
    null,
  );
  const [devices, setDevices] = useState<Device[]>([]);
  /** The device shows without a saved patch play on (the last one chosen); null: the system default. */
  const [device, setDevice] = useState<string | null>(() => localStorage.getItem(DEVICE_KEY));
  const [patching, setPatching] = useState(false);
  const [showingKeys, setShowingKeys] = useState(false);
  const [settingUp, setSettingUp] = useState(false);
  const [oscSettings, setOscSettings] = useState<OscSettings>(savedOsc);
  const [oscStatus, setOscStatus] = useState<OscStatus | null>(null);
  const [showingOsc, setShowingOsc] = useState(false);
  /** The display patch dialog's view, while it's open. */
  const [displayPatching, setDisplayPatching] = useState<DisplayPatchView | null>(null);
  /** A display patch dialog to open once the device patch dialog closes. */
  const pendingDisplays = useRef<DisplayPatchView | null>(null);
  const deviceRef = useRef(device);
  deviceRef.current = device;
  const [streamOver, setStreamOver] = useState<number | null>(savedStreamOver);
  const streamOverRef = useRef(streamOver);
  streamOverRef.current = streamOver;
  const [switching, setSwitching] = useState(false);
  /** The patch file beside the show that its device patch came from, if it did. */
  const [patchFile, setPatchFile] = useState<string | null>(null);
  const [recent, setRecent] = useState<string[]>(recentShows);
  /** The cue clicked last (the inspector shows it; else the standby cue). */
  const [selected, setSelected] = useState<string | null>(null);
  /** With editing unlocked, the cues selected together (Ctrl- or Shift-click), in list
   * order, the inspected one among them; empty or one: just the inspected cue. */
  const [picked, setPicked] = useState<string[]>([]);
  /** Where a Shift-click range starts: the cue clicked last without Shift. */
  const anchor = useRef<string | null>(null);
  const [detail, setDetail] = useState<CueDetail | null>(null);
  /** The Edit lock: cues can be edited only while it's off. Locked at each start. */
  const [unlocked, setUnlocked] = useState(false);
  const noticeId = useRef(0);
  const showRef = useRef<ShowView | null>(null);
  showRef.current = show;

  const notify = useCallback((text: string) => {
    const id = ++noticeId.current;
    setNotices((n) => [...n.slice(-4), { id, text }]);
    setTimeout(() => setNotices((n) => n.filter((x) => x.id !== id)), 8000);
  }, []);

  /** The show as an edit, undo, redo or save left it (reopened, for a setup change). */
  const edited = useCallback((view: EditView) => {
    const { reopened, display_renames, ...rest } = view;
    // A device renamed keeps its place in the patch saved for this show.
    if (reopened && reopened.patch.how === "saved" && savedPatches()[reopened.path]) {
      savePatch(reopened.path, patchOf(reopened));
    }
    // So does a display renamed, in its display patch.
    const path = showRef.current?.path;
    const saved = path ? savedDisplayPatches()[path] : undefined;
    if (path && saved && display_renames?.length) {
      const displays = { ...saved.displays };
      for (const [from, to] of display_renames) {
        if (from in displays) {
          displays[to] = displays[from];
          delete displays[from];
        }
      }
      saveDisplayPatch(path, { displays });
    }
    setShow((s) => (s ? { ...s, ...(reopened ?? {}), ...rest } : s));
  }, []);

  /** Save the open show's file. Whether it was saved. */
  const saveShow = useCallback(async (): Promise<boolean> => {
    if (!showRef.current) return false;
    try {
      edited(await player.save(false));
      return true;
    } catch (e) {
      const problem = e as SaveProblem;
      if (problem?.kind !== "changed_on_disk") {
        notify(`Not saved: ${errorText(e)}`);
        return false;
      }
      const answer = await message(
        `The show file changed on disk since it was opened (saved from cute's editor?).\n\n` +
          `Save over it anyway? What's there now is kept as ${baseName(problem.backup)}.`,
        { title: "Save show", kind: "warning", buttons: { ok: "Save over it", cancel: "Cancel" } },
      );
      if (answer !== "Save over it" && answer !== "Ok") return false;
      try {
        edited(await player.save(true));
        return true;
      } catch (again) {
        notify(`Not saved: ${errorText(again)}`);
        return false;
      }
    }
  }, [edited, notify]);

  /** Before the open show goes (another opens, it reloads or closes): with
   *  unsaved edits, ask to save them. Whether to go on. */
  const settleEdits = useCallback(async (): Promise<boolean> => {
    const current = showRef.current;
    if (!current?.changed) return true;
    const answer = await message(`Save the changes to ${baseName(current.path)}?`, {
      title: "Unsaved changes",
      kind: "warning",
      buttons: { yes: "Save", no: "Don't save", cancel: "Cancel" },
    });
    if (answer === "Save" || answer === "Yes") return saveShow();
    return answer === "Don't save" || answer === "No";
  }, [saveShow]);

  // (With nothing to undo or redo, the player changes nothing.)
  const undo = useCallback(() => {
    if (!showRef.current) return;
    void player
      .undo()
      .then(edited)
      .catch((e) => notify(errorText(e)));
  }, [edited, notify]);

  const redo = useCallback(() => {
    if (!showRef.current) return;
    void player
      .redo()
      .then(edited)
      .catch((e) => notify(errorText(e)));
  }, [edited, notify]);

  // Closing the window with unsaved edits: ask first.
  useEffect(() => {
    const off = getCurrentWindow().onCloseRequested(async (e) => {
      if (!(await settleEdits())) e.preventDefault();
    });
    return () => void off.then((f) => f());
  }, [settleEdits]);

  const cues = useMemo(() => {
    const byId = new Map<string, CueRow>();
    for (const l of show?.lists ?? []) for (const c of l.cues) byId.set(c.id, c);
    return byId;
  }, [show]);

  /** Cues a fade (or start, stop) can act on, in show order, named by list when there are several. */
  const targets = useMemo(() => {
    const all = show?.lists ?? [];
    return all.flatMap((l) =>
      l.cues.map((c) => ({
        id: c.id,
        label: `${all.length > 1 ? `${l.name || l.id}: ` : ""}${"  ".repeat(c.depth)}${label(c, c.id)}`,
      })),
    );
  }, [show]);

  useEffect(() => {
    const off = [
      onStatus((s) => {
        statusTime.current = s.now;
        setStatus(s);
      }),
      onError(notify),
      // Remote commands, logged as they come (questions aren't: controllers ask often).
      onOsc((line) => setLog((l) => [...l.slice(-199), `${clock(statusTime.current)}  ${"osc".padEnd(8)} ${line}`])),      onCueEvent((e) => {
        if (e.kind === "action" || e.kind === "playhead" || !e.cue) return;
        const s = showRef.current;
        const row = s?.lists.flatMap((l) => l.cues).find((c) => c.id === e.cue);
        // A script error's text already names the cue (and line); the show goes on.
        if (e.kind === "error") notify(`Script error: ${e.text}`);
        const line =
          e.kind === "error"
            ? e.text
            : e.kind === "log"
              ? `${label(row, e.cue!)}: ${e.text}`
              : label(row, e.cue!);
        setLog((l) => [...l.slice(-199), `${clock(e.at)}  ${e.kind.padEnd(8)} ${line}`]);
      }),
    ];
    return () => off.forEach((p) => p.then((f) => f()));
  }, [notify]);

  /**
   * Open a show. `folder`: the media folder to use; undefined means the one
   * last used with this show, if any. `settled`: unsaved edits were already
   * dealt with. Whether the show opened.
   */
  const load = useCallback(
    async (path: string, folder?: string | null, settled = false): Promise<boolean> => {
      if (!settled && !(await settleEdits())) return false;
      const remembered = mediaFolders()[path] ?? null;
      const media = folder === undefined ? remembered : folder;
      setOpening(path);
      setMissing(null);
      try {
        let view: ShowView;
        let patch = savedPatches()[path] ?? null;
        let displayPatch = savedDisplayPatches()[path] ?? null;
        // Nothing chosen on this computer: a patch file beside the show, named like it.
        let besideFile: string | null = null;
        let audioFromFile = false;
        if (!patch || !displayPatch) {
          try {
            const beside = await player.patchBeside(path);
            if (beside) {
              const file = await player.readPatchFile(beside);
              if (!patch && file.audio) {
                patch = file.audio;
                audioFromFile = true;
                besideFile = beside;
              }
              if (!displayPatch && file.displays) {
                displayPatch = file.displays;
                besideFile = beside;
              }
            }
          } catch (e) {
            notify(`The patch file beside the show wasn't used: ${errorText(e)}`);
          }
        }
        try {
          view = await player.open(path, media, patch, deviceRef.current, displayPatch, streamOverRef.current);
        } catch (e) {
          // A remembered folder that has gone away: try beside the show instead.
          const err = e as OpenError;
          if (folder !== undefined || media === null || err?.kind !== "failed") throw e;
          rememberMediaFolder(path, null);
          view = await player.open(path, null, patch, deviceRef.current, displayPatch, streamOverRef.current);
        }
        rememberMediaFolder(path, view.media_folder);
        setRecent(rememberRecent(path));
        setPatchFile(audioFromFile ? besideFile : null);
        if (besideFile) notify(`Using the patch in ${baseName(besideFile)}.`);
        setShow(view);
        setSelected(null);
        setPicked([]);
        setListId(view.lists[0]?.id ?? null);
        setStatus(null);
        setLog([]);
        setShowWarnings(true);
        // Made for devices that aren't here, and nothing saved: ask where it plays.
        const missingDevices = view.patch.slots.filter((s) => s.name && !s.connected);
        const askDevices = view.patch.how !== "saved" && missingDevices.length > 0;
        if (askDevices) {
          notify(
            `This show was made for ${missingDevices.map((s) => `“${s.name}”`).join(", ")}, which isn't connected: ` +
              `choose where it plays.`,
          );
          setPatching(true);
        }
        // Likewise for monitors (after the devices, if both).
        pendingDisplays.current = null;
        setDisplayPatching(null);
        if (view.displays > 0) {
          const displays = await player.displayPatch();
          const missingMonitors = displays.displays.filter((d) => d.name && !d.named_connected);
          if (!displays.saved && missingMonitors.length > 0) {
            notify(
              `This show's displays were made for ${missingMonitors.map((d) => `“${d.name}”`).join(", ")}, ` +
                `which isn't connected: choose where they show.`,
            );
            if (askDevices) pendingDisplays.current = displays;
            else setDisplayPatching(displays);
          }
        }
        return true;
      } catch (e) {
        const err = e as OpenError;
        if (err && typeof err === "object" && err.kind === "missing_media") setMissing({ path, error: err });
        else notify(errorText(e));
        return false;
      } finally {
        setOpening(null);
      }
    },
    [notify, settleEdits],
  );

  const refreshDevices = useCallback(() => {
    player
      .devices()
      .then(setDevices)
      .catch((e) => notify(errorText(e)));
  }, [notify]);
  useEffect(refreshDevices, [refreshDevices]);

  /** Play the open show with `patch`, and save it for the show on this computer. Whether it worked. */
  const applyPatch = useCallback(
    async (patch: Patch): Promise<boolean> => {
      const current = showRef.current;
      if (!current) return false;
      setSwitching(true);
      try {
        const view = await player.setPatch(patch);
        savePatch(current.path, patch);
        setPatchFile(null);
        setShow(view);
        setShowWarnings(true);
        return true;
      } catch (e) {
        notify(errorText(e));
        return false;
      } finally {
        setSwitching(false);
      }
    },
    [notify],
  );

  /** Choose the interface (null: the system default): for the open show, and for shows without a patch. */
  const chooseDevice = useCallback(
    async (name: string | null) => {
      setDevice(name);
      if (name) localStorage.setItem(DEVICE_KEY, name);
      else localStorage.removeItem(DEVICE_KEY);
      const current = showRef.current;
      if (!current) return;
      await applyPatch({ ...patchOf(current), device: name });
    },
    [applyPatch],
  );

  /** Ask for the folder holding a show's media, then open the show with it. */
  const chooseMediaFolder = useCallback(
    async (path: string, current: string | null) => {
      const folder = await openDialog({
        directory: true,
        multiple: false,
        title: "Choose the folder holding the show's media",
        defaultPath: current ?? folderOf(path),
      });
      if (typeof folder === "string") await load(path, folder);
    },
    [load],
  );

  const closeShow = useCallback(async () => {
    if (!(await settleEdits())) return;
    try {
      await player.close();
      setShow(null);
      setStatus(null);
      setLog([]);
    } catch (e) {
      notify(errorText(e));
    }
  }, [notify, settleEdits]);

  /** Close the device patch dialog, then open the display one if it's waiting. */
  const donePatching = useCallback(() => {
    setPatching(false);
    if (pendingDisplays.current) {
      setDisplayPatching(pendingDisplays.current);
      pendingDisplays.current = null;
    }
  }, []);

  const openDisplayPatch = useCallback(() => {
    void player
      .displayPatch()
      .then(setDisplayPatching)
      .catch((e) => notify(errorText(e)));
  }, [notify]);

  /** The display windows were placed again: their problems now are these
   *  (the old ones are gone). Shown under "Before the show". */
  const replaceDisplayWarnings = useCallback((warnings: string[]) => {
    setShow((s) => (s ? { ...s, display_warnings: warnings } : s));
    if (warnings.length > 0) setShowWarnings(true);
  }, []);

  /** Place the displays by `patch` (null: by the show's names), and save it for the show. */
  const applyDisplayPatch = useCallback(
    async (patch: DisplayPatch | null) => {
      const current = showRef.current;
      setDisplayPatching(null);
      if (!current) return;
      try {
        const { warnings } = await player.setDisplayPatch(patch);
        saveDisplayPatch(current.path, patch);
        replaceDisplayWarnings(warnings);
      } catch (e) {
        notify(errorText(e));
      }
    },
    [notify, replaceDisplayWarnings],
  );

  /** Save where the open show's sound and pictures go, to use on another computer (or later). */
  const savePatchFile = useCallback(async () => {
    const current = showRef.current;
    if (!current) return;
    try {
      const path = await saveDialog({
        title: "Save the patch",
        defaultPath: await player.patchFileFor(current.path),
        filters: PATCH_FILTERS,
      });
      if (typeof path !== "string") return;
      await player.savePatchFile(path, current.title, patchOf(current));
      notify(`Saved the patch to ${baseName(path)}.`);
    } catch (e) {
      notify(errorText(e));
    }
  }, [notify]);

  /** Play and show the open show by a patch file, and keep it for the show on this computer. */
  const loadPatchFile = useCallback(async () => {
    const current = showRef.current;
    if (!current) return;
    let file: PatchFileView;
    try {
      const path = await openDialog({
        title: "Load a patch",
        multiple: false,
        directory: false,
        defaultPath: folderOf(current.path),
        filters: PATCH_FILTERS,
      });
      if (typeof path !== "string") return;
      file = await player.readPatchFile(path);
    } catch (e) {
      notify(errorText(e));
      return;
    }
    const name = baseName(file.path);
    if (!file.audio && !file.displays) {
      notify(`${name} doesn't say where anything goes.`);
      return;
    }
    const notes: string[] = [];
    if (file.show && current.title && file.show !== current.title) notes.push(`it was made for “${file.show}”`);
    if (file.audio) {
      const ids = new Set(current.patch.slots.map((s) => s.id));
      const unknown = Object.keys(file.audio.slots).filter((id) => !ids.has(id));
      if (unknown.length > 0) notes.push(`this show has no audio device ${unknown.map((id) => `“${id}”`).join(", ")}`);
      if (!(await applyPatch(file.audio))) return;
    }
    if (file.displays && current.displays > 0) {
      try {
        const view = await player.displayPatch();
        const ids = new Set(view.displays.map((d) => d.id));
        const unknown = Object.keys(file.displays.displays).filter((id) => !ids.has(id));
        if (unknown.length > 0) notes.push(`this show has no display ${unknown.map((id) => `“${id}”`).join(", ")}`);
      } catch {
        // Only for the note: placing the displays says what's wrong.
      }
      await applyDisplayPatch(file.displays);
    }
    notify(
      notes.length > 0
        ? `Loaded the patch from ${name} (${notes.join("; ")}: those parts were left out).`
        : `Loaded the patch from ${name}.`,
    );
  }, [notify, applyPatch, applyDisplayPatch]);

  const identifyMonitors = useCallback(() => {
    void player.identifyMonitors().catch((e) => notify(errorText(e)));
  }, [notify]);

  const showDisplays = useCallback(() => {
    void player
      .showDisplays()
      .then(replaceDisplayWarnings)
      .catch((e) => notify(errorText(e)));
  }, [notify, replaceDisplayWarnings]);

  const chooseFile = useCallback(async () => {
    const path = await openDialog({
      multiple: false,
      directory: false,
      filters: [{ name: "cute show", extensions: ["yaml", "yml", "json"] }],
    });
    if (typeof path === "string") await load(path);
  }, [load]);

  // A new blank show (one empty list "Main", titled after the file), opened
  // with editing unlocked.
  const newShow = useCallback(async () => {
    if (!(await settleEdits())) return;
    let path = await saveDialog({
      title: "New show",
      defaultPath: "New show.yaml",
      filters: [{ name: "cute show", extensions: ["yaml", "yml", "json"] }],
    });
    if (typeof path !== "string") return;
    if (!/\.(ya?ml|json)$/i.test(path)) path += ".yaml";
    try {
      await player.newShow(path);
    } catch (e) {
      notify(`The new show wasn't made: ${errorText(e)}`);
      return;
    }
    if (await load(path, null, true)) setUnlocked(true);
  }, [load, notify, settleEdits]);

  // A show named on the command line. (Strict mode runs effects twice in dev: once is enough.)
  const askedInitial = useRef(false);
  useEffect(() => {
    if (askedInitial.current) return;
    askedInitial.current = true;
    void player.initial().then((path) => {
      if (path) void load(path);
    });
  }, [load]);

  const list = show?.lists.find((l) => l.id === listId) ?? show?.lists[0] ?? null;

  // Remote GO and standby moves act on the list shown.
  const shownList = list?.id;
  useEffect(() => {
    if (shownList) void player.showList(shownList).catch(() => {});
  }, [shownList]);

  /** Listen for remote control (or stop) as the settings say, and keep them. */
  const applyOsc = useCallback(
    async (settings: OscSettings, keep = true) => {
      if (keep) {
        localStorage.setItem(OSC_KEY, JSON.stringify(settings));
        setOscSettings(settings);
      }
      try {
        const s = await player.setOsc(settings);
        setOscStatus(s);
        if (s.error) notify(`Remote control: ${s.error}`);
      } catch (e) {
        notify(`Remote control: ${errorText(e)}`);
      }
    },
    [notify],
  );
  // Listening, if it was left on, from the start.
  useEffect(() => {
    const s = savedOsc();
    if (s.enabled) void applyOsc(s, false);
  }, [applyOsc]);
  const warnings = show ? [...show.warnings, ...show.display_warnings] : [];
  const showPath = show?.path;
  useEffect(() => setWarningsOpen(false), [showPath]);
  // The engine's playhead for the list shown: null once GO has passed its last
  // cue (end of list, nothing to GO). Only a list it hasn't reported on yet
  // (just opened) shows its first cue meanwhile.
  const reported = list ? status?.playheads.find(([l]) => l === list.id) : undefined;
  const playhead = list ? (reported ? reported[1] : (list.cues[0]?.id ?? null)) : null;
  const running = new Map<string, Run>((status?.running ?? []).map((r) => [r.cue, r]));
  const call = useCallback((p: Promise<void>) => void p.catch((e) => notify(errorText(e))), [notify]);
  const anythingRunning = (status?.running.length ?? 0) > 0;
  const defaultDevice = devices.find((d) => d.default);

  const go = useCallback(() => list && call(player.go(list.id)), [list, call]);
  const stopAll = useCallback(() => show && call(player.stopAll()), [show, call]);
  const moveStandby = useCallback(
    (by: number) => {
      if (!list || list.cues.length === 0) return;
      const i = list.cues.findIndex((c) => c.id === playhead);
      // From the end of the list, ↓ starts again at the top and ↑ steps back to the last cue.
      const next = i < 0 ? (by > 0 ? 0 : list.cues.length - 1) : Math.min(list.cues.length - 1, Math.max(0, i + by));
      setSelected(list.cues[next].id);
      setPicked([]);
      anchor.current = list.cues[next].id;
      call(player.standby(list.id, list.cues[next].id));
    },
    [list, playhead, call],
  );

  // The operator's keys. Space is taken before buttons see it, so a focused
  // button never turns GO into a click on itself.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // The inspector is waiting for a shortcut: it takes the key (Esc still stops all).
      if (keyCapture.active && e.key !== "Escape") return;
      // A cue's shortcut: start the cues it belongs to (not moving the standby).
      const shortcut = () => {
        const name = keyName(e);
        if (!name || e.repeat) return false;
        const s = showRef.current;
        if (!s?.lists.some((l) => l.cues.some((c) => c.hotkeys.includes(name)))) return false;
        e.preventDefault();
        call(player.pressKey(name));
        return true;
      };
      // The web view would reload the page on F5 / Ctrl+R, blanking the window mid-show.
      if (e.key === "F5" || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "r")) {
        e.preventDefault();
        const t = e.target;
        if (!(t instanceof HTMLInputElement || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement))
          shortcut();
        return;
      }
      // Menus and fields keep their keys, except Esc: stop all works from anywhere.
      // A level fader isn't a field: GO must still go after riding one.
      const inField =
        (e.target instanceof HTMLInputElement && e.target.type !== "range") ||
        e.target instanceof HTMLSelectElement ||
        e.target instanceof HTMLTextAreaElement;
      const ctrl = e.ctrlKey || e.metaKey;
      // Save works from a field too (it saves what's been edited, not the field).
      if (ctrl && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (showRef.current?.changed) void saveShow();
        return;
      }
      if (inField && e.key !== "Escape") return;
      // Undo and redo the show's edits (in a field, the field's own).
      if (ctrl && e.key.toLowerCase() === "z") {
        e.preventDefault();
        if (e.shiftKey) redo();
        else undo();
        return;
      }
      if (ctrl && e.key.toLowerCase() === "y") {
        e.preventDefault();
        redo();
        return;
      }
      if (e.key === " " && !e.repeat) {
        e.preventDefault();
        go();
      } else if (e.key === " ") {
        e.preventDefault();
      } else if (e.key === "Escape") {
        e.preventDefault();
        stopAll();
      } else if (e.shiftKey && unlocked && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        // Editing: Shift+↑ ↓ select more cues (the cues' own keys, below).
      } else if (e.key === "ArrowDown" && !e.altKey) {
        e.preventDefault();
        moveStandby(1);
      } else if (e.key === "ArrowUp" && !e.altKey) {
        e.preventDefault();
        moveStandby(-1);
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "o") {
        e.preventDefault();
        void chooseFile();
      } else shortcut();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [go, stopAll, moveStandby, chooseFile, saveShow, undo, redo, unlocked, call]);

  const standbyRow = playhead ? cues.get(playhead) : undefined;

  // Every cue shortcut in the show, by key: the Shortcuts panel.
  const shortcuts = useMemo(() => {
    const all = (show?.lists ?? []).flatMap((l) => l.cues.flatMap((cue) => cue.hotkeys.map((key) => ({ key, cue, list: l }))));
    return all.sort((a, b) => keyLabel(a.key).localeCompare(keyLabel(b.key), undefined, { numeric: true }));
  }, [show]);
  const shortcutClashes = useMemo(() => {
    const seen = new Map<string, number>();
    for (const s of shortcuts) seen.set(s.key, (seen.get(s.key) ?? 0) + 1);
    return new Set([...seen].filter(([, n]) => n > 1).map(([k]) => k));
  }, [shortcuts]);
  // The inspector's cue: locked, the standby cue; editing, the one clicked or
  // moved to last (so a GO doesn't take it away mid-edit), if it's in the
  // list shown (a cue added there goes after it, so it must be).
  const selectedHere = !!selected && !!list?.cues.some((c) => c.id === selected);
  const inspected = unlocked && selectedHere ? selected : playhead;
  // The cues the Cue menu acts on: those selected together, else the inspected one.
  const pickedHere = unlocked && list ? list.cues.filter((c) => picked.includes(c.id)).map((c) => c.id) : [];
  const selection: string[] = pickedHere.length > 1 ? pickedHere : inspected ? [inspected] : [];
  const several = selection.length > 1;
  const selectionRef = useRef(selection);
  selectionRef.current = selection;

  /** The Edit lock, from the menu or the inspector's bar. */
  const toggleLock = () => {
    if (unlocked) {
      // A field being typed in keeps what's typed: leaving it commits it.
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    } else setSelected(playhead);
    setPicked([]);
    setUnlocked(!unlocked);
  };
  /** Select more cues: Ctrl-click adds a cue or takes it out; Shift-click (and
   * Shift+↑ ↓) selects the cues from the anchor to it. The cue reached is inspected. */
  const pick = useCallback(
    (id: string, how: "toggle" | "range") => {
      if (!list) return;
      const order = list.cues.map((c) => c.id);
      const now = selectionRef.current;
      let next: string[];
      if (how === "toggle") {
        next = now.includes(id) ? now.filter((x) => x !== id) : [...now, id];
        anchor.current = id;
      } else {
        const from = anchor.current && order.includes(anchor.current) ? anchor.current : (now[0] ?? id);
        const [a, b] = [order.indexOf(from), order.indexOf(id)].sort((x, y) => x - y);
        next = order.slice(a, b + 1);
      }
      next = order.filter((x) => next.includes(x));
      setPicked(next);
      const focus = next.includes(id) ? id : (next.at(-1) ?? null);
      if (focus) setSelected(focus);
    },
    [list],
  );
  const lists = show?.lists;
  useEffect(() => {
    if (!inspected || !lists) {
      setDetail(null);
      return;
    }
    let current = true;
    player
      .cueDetail(inspected)
      .then((d) => current && setDetail(d))
      .catch(() => current && setDetail(null));
    return () => {
      current = false;
    };
    // Again after each edit (which gives new lists).
  }, [inspected, lists]);
  // Several selected: each one's fields, for the inspector to show what they share.
  const [severalDetails, setSeveralDetails] = useState<CueDetail[] | null>(null);
  const selectionKey = several ? selection.join("\n") : "";
  useEffect(() => {
    if (!selectionKey || !lists) {
      setSeveralDetails(null);
      return;
    }
    let current = true;
    Promise.all(selectionKey.split("\n").map((id) => player.cueDetail(id)))
      .then((all) => current && setSeveralDetails(all))
      .catch(() => current && setSeveralDetails(null));
    return () => {
      current = false;
    };
  }, [selectionKey, lists]);

  const editCue = useCallback(
    (edit: EditRequest): Promise<boolean> =>
      player
        .edit(edit)
        .then((view) => {
          edited(view);
          return true;
        })
        .catch((e) => {
          notify(`Not changed: ${errorText(e)}`);
          return false;
        }),
    [edited, notify],
  );

  /** Set (null: remove) a cue's shortcut: not one of the player's keys; shared, with a warning. */
  const setShortcut = useCallback(
    async (cue: string, key: string | null) => {
      if (key) {
        const own = playerKey(key);
        if (own) {
          notify(`Not set: ${own}`);
          return;
        }
      }
      if (!(await editCue({ kind: "hotkey", cue, key }))) return;
      if (!key) return;
      const others = (showRef.current?.lists ?? [])
        .flatMap((l) => l.cues)
        .filter((c) => c.id !== cue && c.hotkeys.includes(key));
      if (others.length)
        notify(
          `${keyLabel(key)} is also the shortcut of ${others.map((c) => label(c, c.id)).join(", ")}: pressing it starts ${others.length > 1 ? "them all" : "both"}.`,
        );
    },
    [editCue, notify],
  );

  // A cell of the cue list being typed in (double-clicked, unlocked).
  const [editingCell, setEditingCell] = useState<{ cue: string; col: ColumnId } | null>(null);
  useEffect(() => setEditingCell(null), [unlocked, listId]);
  // A plain click on one of several selected cues waits a moment: a double-click
  // there edits them all, so it mustn't take the others out first.
  const clickTimer = useRef<number | null>(null);
  const cancelClick = () => {
    if (clickTimer.current !== null) window.clearTimeout(clickTimer.current);
    clickTimer.current = null;
  };
  /** Change a field from a cell: a selected cue's change goes to all selected
   * (one undo), unless it's a number or a name; a length only to waits and fades. */
  const editCell = (c: CueRow, col: ColumnId, path: string[], value: unknown) => {
    const sel = selectionRef.current;
    let targets = sharedColumn(col) && sel.length > 1 && sel.includes(c.id) ? sel : [c.id];
    if (col === "length") targets = targets.filter((id) => ["wait", "fade"].includes(cues.get(id)?.kind ?? ""));
    if (targets.length === 0) return;
    // A change (+= or -=): each cue from its own value.
    if (value instanceof Change) {
      const values = targets.flatMap((id) => {
        const v = value.of(cues.get(id));
        return v === KEEP ? [] : [{ cue: id, value: v }];
      });
      if (values.length === 0) return;
      void editCue(
        values.length > 1
          ? { kind: "field_each", path, values }
          : { kind: "field", cue: values[0].cue, path, value: values[0].value },
      );
      return;
    }
    void editCue(
      targets.length > 1
        ? { kind: "field_all", cues: targets, path, value }
        : { kind: "field", cue: targets[0], path, value },
    );
  };
  /** Tab from a cell: the next one that edits, along the row then down the list. */
  const tabCell = (from: { cue: string; col: ColumnId }, back: boolean) => {
    if (!list) return setEditingCell(null);
    const spots: { cue: string; col: ColumnId }[] = [];
    for (const c of list.cues)
      for (const col of columns.shown) if (editableColumn(col.id, c)) spots.push({ cue: c.id, col: col.id });
    const at = spots.findIndex((s) => s.cue === from.cue && s.col === from.col);
    setEditingCell(spots[at + (back ? -1 : 1)] ?? null);
  };

  const keepLevels = useCallback(
    (cue: string) =>
      void player
        .keepLevels(cue)
        .then(edited)
        .catch((e) => notify(`Not kept: ${errorText(e)}`)),
    [edited, notify],
  );

  // Adding, moving, grouping and deleting cues, and changing a cue's file:
  // behind the Edit lock, with nothing running (the show is reopened).
  const canRestructure = !!show && unlocked && !anythingRunning && opening === null;
  const restructureNote = !show
    ? "No show open."
    : !unlocked
      ? "Unlock editing (Edit menu) to add, move or delete cues."
      : anythingRunning
        ? "Stop the show to add, move or delete cues."
        : "Cues are added after the selected one. Drag cues to move them; Ctrl- or Shift-click to select several.";

  // A cue the native side made (added, grouped, duplicated): select it, stand it by.
  // Several duplicated: all selected, the first stood by.
  const selectMade = useCallback(
    (view: EditView) => {
      edited(view);
      if (view.added && list) {
        setSelected(view.added);
        setPicked(view.added_all && view.added_all.length > 1 ? view.added_all : []);
        anchor.current = view.added;
        call(player.standby(list.id, view.added));
      }
    },
    [edited, list, call],
  );

  const restructure = useCallback(
    (what: string, ask: () => Promise<EditView>) =>
      void ask()
        .then(selectMade)
        .catch((e) => notify(`Not ${what}: ${errorText(e)}`)),
    [selectMade, notify],
  );

  // These act on the selection: the cues selected together, else the inspected one.
  const nudgeCue = useCallback(
    (up: boolean) => {
      const sel = selectionRef.current;
      if (sel.length) restructure("moved", () => player.nudgeCues(sel, up));
    },
    [restructure],
  );
  const moveCues = useCallback(
    (moving: string[], to: Spot) => restructure("moved", () => player.moveCues(moving, to)),
    [restructure],
  );
  const duplicateCue = useCallback(() => {
    const sel = selectionRef.current;
    if (sel.length) restructure("duplicated", () => player.duplicateCues(sel));
  }, [restructure]);
  const groupCue = useCallback(() => {
    const sel = selectionRef.current;
    if (sel.length) restructure("grouped", () => player.groupCues(sel));
  }, [restructure]);
  const selectedGroups = selection.filter((id) => cues.get(id)?.kind === "group");
  const ungroupCue = useCallback(() => {
    const groups = selectionRef.current.filter((id) => cues.get(id)?.kind === "group");
    if (groups.length) restructure("ungrouped", () => player.ungroupCues(groups));
  }, [cues, restructure]);

  const changeFile = useCallback(async () => {
    if (!show || !detail?.media) return;
    const picked = await openDialog({
      title: `Choose a new file for ${label(cues.get(detail.id), detail.id)}`,
      multiple: false,
      directory: false,
      defaultPath: show.media_folder ?? folderOf(show.path),
      filters: MEDIA_FILTERS[detail.kind] ? [MEDIA_FILTERS[detail.kind]] : [],
    });
    if (typeof picked !== "string") return;
    restructure("changed", () => player.changeFile(detail.id, picked));
  }, [show, detail, cues, restructure]);

  // Dragging a cue to move it: past a few pixels, the row under the pointer
  // says where it goes (its top half: before it; bottom half: after it; a
  // group's lower part: into it), below the last row: the list's end. A
  // selected cue drags all the selected ones along.
  const [drag, setDrag] = useState<{ cues: string[]; spot: Spot | null; over: string | null; at: string } | null>(
    null,
  );
  const dragStart = useRef<{ cues: string[]; x: number; y: number } | null>(null);
  const dragged = useRef(false);
  const listCues = list?.cues;
  useEffect(() => {
    if (!canRestructure || !listCues) return;
    const onMove = (e: MouseEvent) => {
      const start = dragStart.current;
      if (!start) return;
      if (!dragged.current && Math.hypot(e.clientX - start.x, e.clientY - start.y) < 6) return;
      dragged.current = true;
      setDrag({ cues: start.cues, ...spotAt(listCues, start.cues, e.clientX, e.clientY) });
    };
    const onUp = (e: MouseEvent) => {
      const start = dragStart.current;
      dragStart.current = null;
      if (!start || !dragged.current) return;
      const { spot } = spotAt(listCues, start.cues, e.clientX, e.clientY);
      setDrag(null);
      if (spot) moveCues(start.cues, spot);
      // The click that ends a drag doesn't select a cue.
      setTimeout(() => (dragged.current = false), 0);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      dragStart.current = null;
      setDrag(null);
    };
  }, [canRestructure, listCues, moveCues]);

  // Files dropped on the window: a show file opens; media files (unlocked,
  // nothing running) dropped on the cue list are added as cues where they
  // land, one on the inspector gives its cue that file. While they're
  // dragged over, where they'd go is shown.
  const [fileDrag, setFileDrag] = useState<{ zone: "list" | "inspector"; over: string | null; at: string } | null>(
    null,
  );
  const dragPaths = useRef<string[]>([]);
  const onFileDrop = useRef<(e: DragDropEvent) => void>(() => {});
  onFileDrop.current = (e) => {
    if (e.type === "leave") {
      setFileDrag(null);
      return;
    }
    if (e.type === "enter") dragPaths.current = e.paths;
    const paths = e.type === "over" ? dragPaths.current : e.paths;
    const ratio = window.devicePixelRatio || 1;
    const x = e.position.x / ratio;
    const y = e.position.y / ratio;
    const media = paths.flatMap((path) => {
      const kind = mediaKind(path);
      return kind ? [{ kind, path }] : [];
    });
    const onInspector = !!document.elementFromPoint(x, y)?.closest(".bottom");
    const listHere = list;
    if (e.type !== "drop") {
      if (!media.length || !canRestructure || !listHere) setFileDrag(null);
      else if (onInspector) setFileDrag(detail?.media ? { zone: "inspector", over: null, at: "" } : null);
      else {
        const { spot, over, at } = spotAt(listHere.cues, [], x, y);
        // Anywhere else but the inspector: the list's end.
        const last = listHere.cues.at(-1)?.id ?? null;
        setFileDrag(spot ? { zone: "list", over, at } : { zone: "list", over: last, at: last ? "after" : "" });
      }
      return;
    }
    setFileDrag(null);
    if (!media.length) {
      const showFile = paths.find((p) => SHOW_EXTENSIONS.includes(extensionOf(p)));
      if (showFile) void load(showFile);
      else if (paths.length) notify(`Not opened: ${fileName(paths[0])} isn't a show, sound, video or picture file.`);
      return;
    }
    if (!show || !listHere) return notify("Open a show first, then drop media files on its cue list.");
    if (!unlocked) return notify("Unlock editing to add cues or change a cue's file by dropping files.");
    if (anythingRunning) return notify("Stop the show to add cues or change a cue's file.");
    if (opening !== null) return;
    if (onInspector) {
      if (!detail) return notify("No cue selected: drop the file on the cue list to add a cue.");
      const name = cueWords(cues.get(detail.id), detail.id);
      if (!detail.media) return notify(`Not changed: ${name} has no file.`);
      if (paths.length > 1) return notify("Drop one file on the inspector to change the cue's file.");
      const [file] = media;
      if (file.kind !== detail.kind) {
        return notify(
          `Not changed: ${fileName(file.path)} is ${KIND_WORDS[file.kind]} file, and ${name} is ${KIND_WORDS[detail.kind] ?? detail.kind} cue.`,
        );
      }
      restructure("changed", () => player.changeFile(detail.id, file.path));
      return;
    }
    const spot = spotAt(listHere.cues, [], x, y).spot;
    restructure("added", () => player.addFiles(listHere.id, spot, media));
    const skipped = paths.filter((p) => !mediaKind(p));
    if (skipped.length === 1) notify(`Skipped ${fileName(skipped[0])}: it isn't a sound, video or picture file.`);
    else if (skipped.length > 1) notify(`Skipped ${skipped.length} files that aren't sound, video or picture files.`);
  };
  useEffect(() => {
    const off = getCurrentWebview().onDragDropEvent((e) => onFileDrop.current(e.payload));
    return () => void off.then((f) => f());
  }, []);

  const addCue = useCallback(
    async (kind: string) => {
      if (!show || !list) return;
      let file: string | null = null;
      const filter = MEDIA_FILTERS[kind];
      if (filter) {
        const picked = await openDialog({
          title: `Add ${kind} cue: choose its file`,
          multiple: false,
          directory: false,
          defaultPath: show.media_folder ?? folderOf(show.path),
          filters: [filter],
        });
        if (typeof picked !== "string") return;
        file = picked;
      }
      restructure("added", () => player.addCue(list.id, inspected ?? null, kind, file));
    },
    [show, list, inspected, restructure],
  );

  const deleteCue = useCallback(() => {
    const sel = selectionRef.current;
    if (!sel.length) return;
    void player
      .deleteCues(sel)
      .then((view) => {
        edited(view);
        setPicked([]);
      })
      .catch((e) => notify(`Not deleted: ${errorText(e)}`));
  }, [edited, notify]);

  // Cue lists: adding and deleting reopen the show (nothing running);
  // renaming doesn't, so it's allowed whenever editing is unlocked.
  /** The list whose tab is being renamed. */
  const [renamingList, setRenamingList] = useState<string | null>(null);
  const renameCancelled = useRef(false);
  const addList = useCallback(() => {
    void player
      .addList()
      .then((view) => {
        edited(view);
        if (view.added_list) {
          setListId(view.added_list);
          setRenamingList(view.added_list);
        }
      })
      .catch((e) => notify(`No list added: ${errorText(e)}`));
  }, [edited, notify]);
  const renameList = useCallback(
    (id: string, name: string) => {
      setRenamingList(null);
      const before = showRef.current?.lists.find((l) => l.id === id);
      if (!before || before.name === name.trim()) return;
      void player
        .renameList(id, name)
        .then(edited)
        .catch((e) => notify(`Not renamed: ${errorText(e)}`));
    },
    [edited, notify],
  );
  const deleteList = useCallback(async () => {
    if (!list) return;
    const shown = list.name ? `“${list.name}”` : "this cue list";
    const count = (list.cues ?? []).filter((c) => c.depth === 0).length;
    const answer = await message(
      count > 0
        ? `Delete ${shown} and its ${count} cue${count === 1 ? "" : "s"}? Undo brings them back.`
        : `Delete ${shown}? Undo brings it back.`,
      { title: "Delete cue list", kind: "warning", buttons: { ok: "Delete", cancel: "Cancel" } },
    );
    if (answer !== "Delete" && answer !== "Ok") return;
    void player
      .deleteList(list.id)
      .then(edited)
      .catch((e) => notify(`Not deleted: ${errorText(e)}`));
  }, [list, edited, notify]);

  // Outside fields: Delete deletes the selected cues (undo brings them back),
  // Alt+↑ ↓ move them, Ctrl+D duplicates them, Ctrl+G groups them,
  // Ctrl+Shift+G ungroups the groups among them. Editing, Shift+↑ ↓ select
  // more cues and Ctrl+A all the list's.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target;
      if (t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement) return;
      // Not the cues' keys while Show Setup is open (Delete there isn't for a cue).
      if (settingUp) return;
      const ctrl = e.ctrlKey || e.metaKey;
      const key = e.key.toLowerCase();
      const act = (f: () => void) => {
        e.preventDefault();
        if (canRestructure && selectionRef.current.length > 0) f();
      };
      if (unlocked && list && e.shiftKey && !e.altKey && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        e.preventDefault();
        const order = list.cues.map((c) => c.id);
        const i = inspected ? order.indexOf(inspected) : -1;
        const to = order[Math.min(order.length - 1, Math.max(0, i + (e.key === "ArrowDown" ? 1 : -1)))];
        if (to) pick(to, "range");
      } else if (unlocked && list && ctrl && key === "a") {
        e.preventDefault();
        setPicked(list.cues.map((c) => c.id));
      } else if (e.key === "Delete") act(deleteCue);
      else if (e.altKey && e.key === "ArrowUp") act(() => nudgeCue(true));
      else if (e.altKey && e.key === "ArrowDown") act(() => nudgeCue(false));
      else if (ctrl && key === "d") act(duplicateCue);
      else if (ctrl && key === "g" && e.shiftKey) act(ungroupCue);
      else if (ctrl && key === "g") act(groupCue);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [
    canRestructure,
    unlocked,
    list,
    inspected,
    pick,
    deleteCue,
    nudgeCue,
    duplicateCue,
    groupCue,
    ungroupCue,
    settingUp,
  ]);

  return (
    <div className="app">
      <header className="topbar">
        <h1>
          <img className="logo" src="./logo-64.png" alt="" /> cute player
        </h1>
        <MenuBar>
          <Menu name="Show">
            <MenuItem onSelect={() => void newShow()} disabled={opening !== null}>
              New show…
            </MenuItem>
            <MenuItem onSelect={() => void chooseFile()} disabled={opening !== null} shortcut="Ctrl+O">
              Open show…
            </MenuItem>
            {recent.length > 0 && (
              <>
                <MenuSeparator />
                <MenuNote heading>Recent</MenuNote>
                {recent.map((p) => (
                  <MenuItem key={p} onSelect={() => void load(p)} disabled={opening !== null} title={p}>
                    {baseName(p)} <span className="muted">{baseName(folderOf(p))}</span>
                  </MenuItem>
                ))}
              </>
            )}
            <MenuSeparator />
            <MenuItem
              onSelect={() => void saveShow()}
              disabled={!show?.changed}
              shortcut="Ctrl+S"
              title="Write the edits to the show file (the file as it was is kept as .bak)"
            >
              Save show
            </MenuItem>
            <MenuSeparator />
            <MenuItem
              onSelect={() => show && void load(show.path, show.media_folder)}
              disabled={!show || opening !== null || anythingRunning}
              title={anythingRunning ? "Stop the show first" : "Read the show file and its media again"}
            >
              Reload show
            </MenuItem>
            <MenuItem
              onSelect={() => void closeShow()}
              disabled={!show || anythingRunning}
              title={anythingRunning ? "Stop the show first" : undefined}
            >
              Close show
            </MenuItem>
            <MenuSeparator />
            <MenuItem
              onSelect={() => void loadPatchFile()}
              disabled={!show || anythingRunning || switching || opening !== null}
              title={
                anythingRunning
                  ? "Stop the show first"
                  : "Play and show it by a patch file (saved here, or on another computer)"
              }
            >
              Load patch…
            </MenuItem>
            <MenuItem
              onSelect={() => void savePatchFile()}
              disabled={!show}
              title="Save where its sound and pictures go, to take to another computer"
            >
              Save patch…
            </MenuItem>
            <MenuSeparator />
            <MenuItem
              onSelect={() => setShowingOsc(true)}
              title="Run the show from a controller on the network, by OSC (QLab's addresses)"
            >
              Remote control (OSC)…
            </MenuItem>
          </Menu>

          <Menu name="Edit">
            <MenuItem onSelect={undo} disabled={!show?.can_undo} shortcut="Ctrl+Z">
              Undo
            </MenuItem>
            <MenuItem onSelect={redo} disabled={!show?.can_redo} shortcut="Ctrl+Shift+Z">
              Redo
            </MenuItem>
            <MenuSeparator />
            <MenuItem
              onSelect={toggleLock}
              disabled={!show}
              title="Allow editing cues in the inspector; lock it again for the show"
            >
              {unlocked ? "Lock editing" : "Unlock editing"}
            </MenuItem>
            <MenuNote>Running cues play on as they started; an edit applies from a cue's next start.</MenuNote>
            <MenuSeparator />
            <MenuItem
              onSelect={() => setSettingUp(true)}
              disabled={!show || opening !== null}
              title="The show's title, media folder, audio outputs and devices"
            >
              Show setup…
            </MenuItem>
          </Menu>

          <Menu name="Cue">
            <MenuNote>{restructureNote}</MenuNote>
            <MenuSeparator />
            {ADD_KINDS.map(([kind, text]) => (
              <MenuItem key={kind} disabled={!canRestructure} onSelect={() => void addCue(kind)}>
                {text}
              </MenuItem>
            ))}
            <MenuSeparator />
            <MenuItem
              disabled={!canRestructure || selection.length === 0}
              onSelect={() => nudgeCue(true)}
              shortcut="Alt+↑"
            >
              Move up
            </MenuItem>
            <MenuItem
              disabled={!canRestructure || selection.length === 0}
              onSelect={() => nudgeCue(false)}
              shortcut="Alt+↓"
            >
              Move down
            </MenuItem>
            <MenuItem disabled={!canRestructure || selection.length === 0} onSelect={duplicateCue} shortcut="Ctrl+D">
              {several ? `Duplicate ${selection.length} cues` : "Duplicate cue"}
            </MenuItem>
            <MenuItem
              disabled={!canRestructure || selection.length === 0}
              onSelect={groupCue}
              shortcut="Ctrl+G"
              title={several ? "Put the selected cues in one new group" : "Put the selected cue in a new group"}
            >
              {several ? `Group ${selection.length} cues` : "Group cue"}
            </MenuItem>
            <MenuItem
              disabled={!canRestructure || selectedGroups.length === 0}
              onSelect={ungroupCue}
              shortcut="Ctrl+Shift+G"
              title="Replace the selected groups with their cues"
            >
              {selectedGroups.length > 1 ? `Ungroup ${selectedGroups.length} groups` : "Ungroup"}
            </MenuItem>
            <MenuSeparator />
            <MenuItem disabled={!canRestructure || selection.length === 0} onSelect={deleteCue} shortcut="Delete">
              {several ? `Delete ${selection.length} cues` : "Delete cue"}
            </MenuItem>
            <MenuSeparator />
            <MenuItem disabled={!canRestructure} onSelect={addList} title="Add an empty cue list, last">
              New cue list
            </MenuItem>
            <MenuItem
              disabled={!show || !unlocked || !list}
              onSelect={() => list && setRenamingList(list.id)}
              title="Rename the cue list shown (or double-click its tab)"
            >
              Rename cue list
            </MenuItem>
            <MenuItem
              disabled={!canRestructure || !list || (show?.lists.length ?? 0) < 2}
              onSelect={() => void deleteList()}
              title={(show?.lists.length ?? 0) < 2 ? "A show needs a cue list" : "Delete the cue list shown, with its cues"}
            >
              Delete cue list…
            </MenuItem>
          </Menu>

          <Menu name="Media">
            <MenuNote>
              {!show
                ? "No show open."
                : show.media_folder
                  ? `Media folder: ${show.media_folder}`
                  : `Media beside the show (${folderOf(show.path)})`}
            </MenuNote>
            <MenuSeparator />
            <MenuItem
              onSelect={() => show && void chooseMediaFolder(show.path, show.media_folder)}
              disabled={!show || opening !== null || anythingRunning}
            >
              Choose media folder…
            </MenuItem>
            <MenuItem
              onSelect={() => show && void load(show.path, null)}
              disabled={!show?.media_folder || opening !== null || anythingRunning}
            >
              Use media beside the show
            </MenuItem>
            {anythingRunning && <MenuNote>Stop the show to change its media: that reloads it.</MenuNote>}
          </Menu>

          <Menu name="Audio" onOpen={refreshDevices}>
            <MenuItem
              onSelect={() => setPatching(true)}
              disabled={!show || anythingRunning || switching || opening !== null}
              title={anythingRunning ? "Stop the show first" : "Where the show's audio devices play on this computer"}
            >
              Device patch…
            </MenuItem>
            <MenuSeparator />
            <MenuNote heading>Main interface</MenuNote>
            {(() => {
              const locked = anythingRunning || switching || opening !== null;
              const current = show ? show.patch.device : device;
              return (
                <>
                  <MenuItem checked={current === null} disabled={locked} onSelect={() => void chooseDevice(null)}>
                    System default{defaultDevice ? ` (${defaultDevice.name})` : ""}
                  </MenuItem>
                  {devices.map((d) => (
                    <MenuItem
                      key={d.name}
                      checked={current === d.name}
                      disabled={locked}
                      onSelect={() => void chooseDevice(d.name)}
                      shortcut={`${d.channels} ch · ${d.rate / 1000} kHz`}
                    >
                      {d.name}
                    </MenuItem>
                  ))}
                  {current && !devices.some((d) => d.name === current) && (
                    <MenuItem checked disabled onSelect={() => {}}>
                      {current} (not connected)
                    </MenuItem>
                  )}
                </>
              );
            })()}
            {anythingRunning && <MenuNote>Stop the show to change device.</MenuNote>}
            <MenuSeparator />
            <MenuNote heading>Stream sounds longer than</MenuNote>
            {STREAM_CHOICES.map(([seconds, label]) => (
              <MenuItem
                key={label}
                checked={streamOver === seconds}
                onSelect={() => {
                  setStreamOver(seconds);
                  localStorage.setItem(STREAM_KEY, seconds === null ? "never" : String(seconds));
                  if (show) notify("The new streaming limit applies when a show is next opened.");
                }}
                title="Longer sounds play from disk as they go, keeping only their first seconds in memory"
              >
                {label}
              </MenuItem>
            ))}
            {streamOver !== null && !STREAM_CHOICES.some(([s]) => s === streamOver) && (
              <MenuItem checked disabled onSelect={() => {}}>
                {streamOver} seconds
              </MenuItem>
            )}
            {show && (
              <>
                <MenuSeparator />
                <MenuNote>
                  Playing on {show.device} · {show.channels} ch · {show.rate} Hz
                  {show.interfaces.length > 1 &&
                    `, and ${show.interfaces
                      .slice(1)
                      .map((i) => `${i.name} (${i.channels} ch · ${i.rate} Hz)`)
                      .join(", ")}`}
                  {show.patch.how === "saved" && patchFile
                    ? ` · patch from ${baseName(patchFile)}`
                    : show.patch.how === "saved"
                    ? " · patch saved for this show"
                    : show.patch.how === "matched"
                      ? " · matched by the show's device name"
                      : ""}
                </MenuNote>
                {status?.followers.map((f) => (
                  <MenuNote key={f.name}>
                    {f.name}:{" "}
                    {f.gap_ms === null
                      ? "finding the main interface's time…"
                      : `${Math.abs(f.gap_ms).toFixed(1)} ms ${f.gap_ms >= 0 ? "ahead of" : "behind"} the main interface`}
                    {` · speed ${f.trim_ppm >= 0 ? "+" : ""}${f.trim_ppm.toFixed(0)} ppm`}
                    {f.jumps > 1 ? ` · jumped ${f.jumps} times` : ""}
                  </MenuNote>
                ))}
              </>
            )}
          </Menu>

          <Menu name="Video">
            <MenuItem
              onSelect={openDisplayPatch}
              disabled={!show || show.displays === 0}
              title="Where the show's video displays show on this computer"
            >
              Display patch…
            </MenuItem>
            <MenuItem onSelect={identifyMonitors} title="Show each monitor's number on it">
              Identify monitors
            </MenuItem>
            <MenuItem onSelect={showDisplays} disabled={!show || show.displays === 0}>
              Show display windows
            </MenuItem>
            <MenuNote>
              {!show
                ? "No show open."
                : show.displays === 0
                  ? "This show has no video or image cues."
                  : `${show.displays} display${show.displays === 1 ? "" : "s"}. Reopens any window that was closed.`}
            </MenuNote>
          </Menu>

          <Menu name="Help">
            <MenuItem onSelect={() => setShowingKeys(true)}>Keyboard shortcuts…</MenuItem>
          </Menu>
        </MenuBar>
        {show && (
          <div className="showinfo" title={show.changed ? `${show.path} (edited, not saved)` : show.path}>
            <strong>
              {show.changed && (
                <span className="unsaved" aria-label="edited, not saved">
                  ●{" "}
                </span>
              )}
              {show.title || baseName(show.path)}
            </strong>
            <span className="muted">
              {show.device}
              {show.interfaces.length > 1 ? ` + ${show.interfaces.length - 1}` : ""}
              {show.media_folder ? ` · media: ${baseName(show.media_folder)}` : ""}
              {show.displays > 0 ? ` · ${show.displays} display${show.displays === 1 ? "" : "s"}` : ""}
            </span>
          </div>
        )}
        <div className="spacer" />
        {oscStatus?.listening && (
          <button
            className="osc-note"
            onClick={() => setShowingOsc(true)}
            title={`Listening for remote control (OSC)${oscStatus.address ? ` at ${oscStatus.address}` : ""}, port ${oscStatus.port}${oscSettings.passcode ? ", with a passcode" : ", no passcode"}`}
          >
            OSC :{oscStatus.port}
          </button>
        )}
        {status && <div className="showclock">{clock(status.now)}</div>}
      </header>

      {showingKeys && <ShortcutsDialog onClose={() => setShowingKeys(false)} />}
      {showingOsc && (
        <OscDialog
          settings={oscSettings}
          status={oscStatus}
          onApply={(s) => void applyOsc(s)}
          onClose={() => setShowingOsc(false)}
        />
      )}
      {cueMenu && show && (
        <CueMenu
          at={cueMenu}
          note={
            !unlocked
              ? "Editing is locked."
              : anythingRunning
                ? "Stop the show to change cues."
                : opening !== null
                  ? "Opening a show…"
                  : undefined
          }
          items={((): CueMenuItem[] => {
            const off = !canRestructure || selection.length === 0;
            const items: CueMenuItem[] = [];
            if (!unlocked)
              items.push({
                label: "Unlock editing",
                title: "Allow editing cues; lock it again for the show",
                onSelect: () => {
                  const cue = cueMenu.cue;
                  toggleLock();
                  // Then the menu's cue is the one selected, not the standby.
                  setSelected(cue);
                  setPicked([]);
                  anchor.current = cue;
                },
              });
            items.push(
              {
                label: several ? `Duplicate ${selection.length} cues` : "Duplicate",
                shortcut: "Ctrl+D",
                title: "A copy just after (a group with its cues)",
                disabled: off,
                onSelect: duplicateCue,
                separated: !unlocked,
              },
              {
                label: several ? `Group ${selection.length} cues` : "Group",
                shortcut: "Ctrl+G",
                disabled: off,
                onSelect: groupCue,
              },
            );
            if (selectedGroups.length > 0)
              items.push({
                label: selectedGroups.length > 1 ? `Ungroup ${selectedGroups.length} groups` : "Ungroup",
                shortcut: "Ctrl+Shift+G",
                disabled: off,
                onSelect: ungroupCue,
              });
            items.push({
              label: several ? `Delete ${selection.length} cues` : "Delete",
              shortcut: "Delete",
              disabled: off,
              onSelect: deleteCue,
              separated: true,
            });
            return items;
          })()}
          onClose={closeCueMenu}
        />
      )}

      {columnsMenu && (
        <ColumnsMenu
          at={columnsMenu}
          hidden={columns.cols.hidden}
          onToggle={columns.toggle}
          onReset={columns.reset}
          onClose={closeColumnsMenu}
        />
      )}

      {patching && show && (
        <PatchDialog
          show={show}
          devices={devices}
          onCancel={donePatching}
          onApply={(patch) => {
            donePatching();
            void applyPatch(patch);
          }}
        />
      )}

      {settingUp && show && (
        <ShowSetupDialog
          show={show}
          locked={!unlocked}
          running={anythingRunning}
          onEdited={edited}
          onClose={() => setSettingUp(false)}
        />
      )}

      {displayPatching && show && !patching && (
        <DisplayPatchDialog
          title={show.title}
          view={displayPatching}
          onCancel={() => setDisplayPatching(null)}
          onApply={(patch) => void applyDisplayPatch(patch)}
          onIdentify={identifyMonitors}
        />
      )}

      {opening && <div className="banner">Opening {opening}… (decoding sounds)</div>}

      {missing && !opening && (
        <div className="overlay">
          <section className="dialog" role="dialog" aria-labelledby="missing-title">
            <h2 id="missing-title">Media not found</h2>
            <p>
              <strong>{baseName(missing.path)}</strong>: {missing.error.message}
            </p>
            <ul className="missing">
              {missing.error.missing.slice(0, 8).map((m) => (
                <li key={m}>{m}</li>
              ))}
              {missing.error.missing.length > 8 && <li className="muted">and {missing.error.missing.length - 8} more</li>}
            </ul>
            <p className="muted small">
              The folder stands for the show's media folder: a cue's <code>media/door.wav</code> is found as{" "}
              <code>door.wav</code> in it, then as <code>media/door.wav</code>, then by its file name alone. Files not
              there are looked for beside the show.
            </p>
            <div className="dialog-buttons">
              <button onClick={() => setMissing(null)}>Cancel</button>
              <button className="primary" onClick={() => chooseMediaFolder(missing.path, missing.error.folder)}>
                Choose media folder…
              </button>
            </div>
          </section>
        </div>
      )}

      {!show && !opening && (
        <main className="empty">
          <img src="./logo-64.png" alt="" width={64} height={64} />
          <p>Open a cute show (.yaml, .yml or .json), or drop one on this window.</p>
          <div className="empty-actions">
            <button className="primary" onClick={chooseFile}>
              Open show…
            </button>
            <button onClick={() => void newShow()}>New show…</button>
          </div>
        </main>
      )}

      {show && list && (
        <main className="stage">
          <section className="controls">
            <button className="go" onClick={go} disabled={!playhead} title="GO (Space)">
              <span className="go-word">GO</span>
              <span className="go-next">{playhead ? label(standbyRow, playhead) : "end of list"}</span>
            </button>
            <button className="stopall" onClick={stopAll} title="Stop all (Esc; twice: at once)">
              Stop all
            </button>
          </section>

          <nav className="tabs">
            {show.lists.map((l) =>
              renamingList === l.id ? (
                <input
                  key={l.id}
                  className="tab tab-rename"
                  aria-label="Cue list name"
                  defaultValue={l.name}
                  placeholder={l.id}
                  autoFocus
                  onFocus={(e) => e.currentTarget.select()}
                  onBlur={(e) => {
                    if (renameCancelled.current) {
                      renameCancelled.current = false;
                      setRenamingList(null);
                    } else renameList(l.id, e.currentTarget.value);
                  }}
                  onKeyDown={(e) => {
                    // Escape also stops the show, as it does from any field.
                    if (e.key === "Escape") renameCancelled.current = true;
                    if (e.key === "Enter" || e.key === "Escape") e.currentTarget.blur();
                  }}
                />
              ) : (
                <button
                  key={l.id}
                  data-list={l.id}
                  className={l.id === list.id ? "tab active" : "tab"}
                  onClick={() => {
                    if (l.id !== list.id) setPicked([]);
                    setListId(l.id);
                  }}
                  onDoubleClick={() => unlocked && setRenamingList(l.id)}
                  title={unlocked ? "Double-click to rename" : undefined}
                >
                  {l.name || l.id}
                </button>
              ),
            )}
            {unlocked && (
              <button
                className="tab tab-add"
                onClick={addList}
                disabled={!canRestructure}
                aria-label="New cue list"
                title={canRestructure ? "New cue list" : "Stop the show to add a cue list"}
              >
                +
              </button>
            )}
          </nav>

          {warnings.length > 0 && showWarnings && (
            // One line until opened, so problems don't push the cue list down.
            <section className={warningsOpen ? "warnings open" : "warnings"} aria-label="Before the show">
              <div className="warnings-bar">
                <button
                  className="warnings-toggle"
                  onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
                  onClick={() => setWarningsOpen(!warningsOpen)}
                  aria-expanded={warningsOpen}
                  title={warningsOpen ? "Hide the problems" : "Show the problems"}
                >
                  <span className="warnings-icon" aria-hidden="true">
                    ⚠
                  </span>
                  <strong>
                    {warnings.length} {warnings.length === 1 ? "problem" : "problems"} before the show
                  </strong>
                  {!warningsOpen && <span className="warnings-first">{warnings[0]}</span>}
                  <Chevron side="bottom" open={!warningsOpen} />
                </button>
                <button
                  className="warnings-close"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => setShowWarnings(false)}
                  aria-label="Dismiss"
                  title="Dismiss until the show is opened again"
                >
                  ×
                </button>
              </div>
              {warningsOpen && (
                <ul>
                  {warnings.map((w, i) => (
                    <li key={i}>{w}</li>
                  ))}
                </ul>
              )}
            </section>
          )}

          <div className="panes">
            <div className="listcol">
            <section className={fileDrag?.zone === "list" && !fileDrag.over ? "cuelist file-target" : "cuelist"}>
              <table className="cues" style={{ minWidth: columns.minWidth }}>
                <colgroup>
                  <col style={{ width: MARK_WIDTH }} />
                  {columns.shown.map((col) => (
                    <col key={col.id} style={col.width ? { width: columns.widthOf(col) } : undefined} />
                  ))}
                </colgroup>
                <thead
                  onContextMenu={(e) => {
                    e.preventDefault();
                    setColumnsMenu({ x: e.clientX, y: e.clientY });
                  }}
                  title="Right-click to choose columns; drag a column's edge to size it"
                >
                  <tr>
                    <th className="mark" />
                    {columns.shown.map((col, i) => {
                      // Name's edge moves the line to the next column: it sizes that one.
                      const sized = col.width ? col : columns.shown[i + 1];
                      return (
                        <th key={col.id} className={col.num ? "num" : undefined} data-col={col.id}>
                          {col.label}
                          {sized ? (
                            <ColumnHandle
                              width={columns.widthOf(sized)}
                              onSize={(px) => columns.resize(sized.id, px)}
                              boundary={sized !== col}
                            />
                          ) : null}
                        </th>
                      );
                    })}
                  </tr>
                </thead>
                <tbody>
                  {list.cues.map((c) => {
                    const run = running.get(c.id);
                    const classes = [
                      c.id === playhead ? "standby" : "",
                      run ? (run.paused ? "paused" : "running") : "",
                      c.armed ? "" : "disarmed",
                      unlocked && selection.includes(c.id) ? "inspected" : "",
                      canRestructure ? "movable" : "",
                      drag?.cues.includes(c.id) ? "dragging" : "",
                      drag?.over === c.id ? `drop-${drag.at}` : "",
                      fileDrag?.zone === "list" && fileDrag.over === c.id ? `drop-${fileDrag.at}` : "",
                    ].join(" ");
                    const fraction = run && run.duration ? Math.min(1, Math.max(0, run.elapsed / run.duration)) : 0;
                    return (
                      <tr
                        key={c.id}
                        className={classes}
                        data-cue={c.id}
                        data-group={c.kind === "group"}
                        ref={c.id === playhead ? (el) => el?.scrollIntoView({ block: "nearest" }) : undefined}
                        onMouseDown={(e) => {
                          if (e.button === 0 && e.shiftKey) e.preventDefault(); // no text selected
                          if (e.button === 0 && canRestructure && !e.shiftKey && !(e.ctrlKey || e.metaKey)) {
                            // A selected cue drags the others selected along.
                            const sel = selectionRef.current;
                            const moving = sel.length > 1 && sel.includes(c.id) ? sel : [c.id];
                            dragStart.current = { cues: moving, x: e.clientX, y: e.clientY };
                          }
                        }}
                        onClick={(e) => {
                          if (dragged.current) return;
                          // The second click of a double-click: that's for the cell.
                          if (e.detail >= 2) return;
                          cancelClick();
                          const ctrl = e.ctrlKey || e.metaKey;
                          if (unlocked && (ctrl || e.shiftKey)) {
                            pick(c.id, ctrl ? "toggle" : "range");
                            return;
                          }
                          const choose = () => {
                            clickTimer.current = null;
                            setSelected(c.id);
                            setPicked([]);
                            anchor.current = c.id;
                            call(player.standby(list.id, c.id));
                          };
                          const sel = selectionRef.current;
                          if (unlocked && sel.length > 1 && sel.includes(c.id))
                            clickTimer.current = window.setTimeout(choose, 300);
                          else choose();
                        }}
                        onContextMenu={(e) => {
                          e.preventDefault();
                          cancelClick();
                          // A cue outside the selection is chosen first, as a click would
                          // (locked, nothing moves: a stray right-click mid-show is harmless).
                          if (unlocked && !selectionRef.current.includes(c.id)) {
                            setSelected(c.id);
                            setPicked([]);
                            anchor.current = c.id;
                            call(player.standby(list.id, c.id));
                          }
                          setCueMenu({ x: e.clientX, y: e.clientY, cue: c.id });
                        }}
                        onDoubleClick={(e) => {
                          if (!unlocked) return;
                          const col = (e.target as HTMLElement).closest("td")?.dataset.col as ColumnId | undefined;
                          if (!col || !editableColumn(col, c)) return;
                          cancelClick();
                          window.getSelection()?.removeAllRanges();
                          setEditingCell({ cue: c.id, col });
                        }}
                      >
                        <td className="mark">{c.id === playhead ? "▶" : run ? (run.paused ? "❚❚" : "●") : ""}</td>
                        {columns.shown.map((col) => {
                          if (editingCell && editingCell.cue === c.id && editingCell.col === col.id) {
                            const field = cellField(col.id, c);
                            const here = editingCell;
                            return (
                              <td
                                key={col.id}
                                data-col={col.id}
                                className="editing"
                                style={col.id === "name" ? { paddingLeft: `${0.5 + c.depth * 1.25}rem` } : undefined}
                              >
                                <CellEditor
                                  text={field.text}
                                  label={col.id === "number" ? "Number" : col.label}
                                  numeric={!["number", "name"].includes(col.id)}
                                  onCommit={(t) => {
                                    const value = field.value(t);
                                    if (value instanceof NotAChange) {
                                      notify(`Not changed: “${value.text}” isn't a change: += or -= then seconds.`);
                                    } else editCell(c, col.id, field.path, value);
                                  }}
                                  onClose={() => setEditingCell((now) => (now === here ? null : now))}
                                  onTab={(back) => tabCell(here, back)}
                                />
                              </td>
                            );
                          }
                          switch (col.id) {
                            case "number":
                              return (
                                <td key={col.id} data-col={col.id}>
                                  {c.number}
                                </td>
                              );
                            case "name":
                              return (
                                <td key={col.id} data-col={col.id} style={{ paddingLeft: `${0.5 + c.depth * 1.25}rem` }}>
                                  {run && run.duration ? (
                                    <div className="fill" style={{ width: `${fraction * 100}%` }} />
                                  ) : null}
                                  <span className="name">{c.name || <span className="muted">{c.kind}</span>}</span>
                                </td>
                              );
                            case "type":
                              return (
                                <td key={col.id} data-col={col.id} className="muted">
                                  {c.kind}
                                </td>
                              );
                            case "target":
                              return (
                                <td key={col.id} data-col={col.id} className="muted">
                                  {c.target ? label(cues.get(c.target), c.target) : ""}
                                </td>
                              );
                            case "pre":
                              return (
                                <td key={col.id} data-col={col.id} className="num">
                                  {c.pre_wait ? clock(c.pre_wait) : ""}
                                </td>
                              );
                            case "length":
                              return (
                                <td key={col.id} data-col={col.id} className="num">
                                  {c.duration ? clock(c.duration) : c.duration === null ? "—" : ""}
                                </td>
                              );
                            case "post":
                              return (
                                <td key={col.id} data-col={col.id} className="num">
                                  {c.post_wait ? clock(c.post_wait) : ""}
                                </td>
                              );
                            case "continue":
                              return (
                                <td key={col.id} data-col={col.id} className="muted">
                                  {unlocked ? (
                                    <ContinueSelect
                                      value={c.continue}
                                      onChange={(v) => editCell(c, "continue", ["continue"], v === "none" ? null : v)}
                                    />
                                  ) : (
                                    CONTINUE[c.continue]
                                  )}
                                </td>
                              );
                          }
                        })}
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </section>
            {layout.bottomOpen && (
              <Splitter
                direction="column"
                panel={bottomRef}
                min={MIN_BOTTOM}
                onSize={(px) => changeLayout({ bottomHeight: px })}
              />
            )}
            {/* A height of its own, whatever it holds: the cue list never jumps. Folded, its bar stays. */}
            <div
              className={[
                "bottom",
                layout.bottomOpen ? "" : "folded",
                fileDrag?.zone === "inspector" ? "file-target" : "",
              ].join(" ")}
              ref={bottomRef}
              style={layout.bottomOpen ? { height: layout.bottomHeight } : undefined}
            >
              <div className="panel-bar">
                <PanelToggle
                  open={layout.bottomOpen}
                  side="bottom"
                  what="the inspector"
                  onToggle={() => changeLayout({ bottomOpen: !layout.bottomOpen })}
                />
                <h2>Inspector</h2>
                {!layout.bottomOpen && (
                  <span className="muted panel-summary">
                    {several
                      ? `${selection.length} cues selected`
                      : detail
                        ? label(cues.get(detail.id), detail.id)
                        : "No cue selected"}
                  </span>
                )}
                <div className="spacer" />
                <LockToggle unlocked={unlocked} onToggle={toggleLock} />
              </div>
              {layout.bottomOpen &&
                (several ? (
                  severalDetails && severalDetails.length === selection.length ? (
                    <Inspector
                      details={severalDetails}
                      locked={!unlocked}
                      onEdit={editCue}
                      onProblem={notify}
                      targetLabel={(id) => label(cues.get(id), id)}
                      targets={targets}
                    />
                  ) : (
                    <section className="inspector selection" aria-label="Selection">
                      <header className="inspector-head">
                        <strong>{selection.length} cues selected</strong>
                      </header>
                    </section>
                  )
                ) : detail ? (
                  <Inspector
                    details={[detail]}
                    locked={!unlocked}
                    onEdit={editCue}
                    onShortcut={(cue, key) => void setShortcut(cue, key)}
                    onChangeFile={canRestructure ? () => void changeFile() : undefined}
                    onProblem={notify}
                    targetLabel={(id) => label(cues.get(id), id)}
                    targets={targets}
                  />
                ) : (
                  <section className="inspector no-cue" aria-label="Inspector">
                    <p className="muted">No cue selected.</p>
                  </section>
                ))}
            </div>
            </div>

            {layout.sideOpen ? (
            <>
            <Splitter direction="row" panel={sideRef} min={MIN_SIDE} onSize={(px) => changeLayout({ sideWidth: px })} />
            <aside className="side" ref={sideRef} style={{ width: layout.sideWidth }}>
              <div className="panel-bar">
                <PanelToggle
                  open
                  side="right"
                  what="Running and Log"
                  onToggle={() => changeLayout({ sideOpen: false })}
                />
                <h2>Running</h2>
              </div>
              {/* Running and the Log scroll apart: a long log never pushes running cues away. */}
              <div className="side-running">
                {(status?.running ?? []).length === 0 && <p className="muted">Nothing running.</p>}
                {(status?.running ?? []).map((r) => (
                  <RunCard
                    key={r.cue}
                    run={r}
                    cue={cues.get(r.cue)}
                    call={call}
                    locked={!unlocked}
                    onKeep={keepLevels}
                  />
                ))}
              </div>
              {show && (
                <div className={layout.shortcutsOpen ? "side-shortcuts" : "side-shortcuts folded"}>
                  <div className="panel-bar">
                    <PanelToggle
                      open={layout.shortcutsOpen}
                      side="bottom"
                      what="the shortcuts"
                      onToggle={() => changeLayout({ shortcutsOpen: !layout.shortcutsOpen })}
                    />
                    <h2>Shortcuts</h2>
                    {!layout.shortcutsOpen && shortcuts.length > 0 && (
                      <span className="muted small">{shortcuts.length}</span>
                    )}
                  </div>
                  {layout.shortcutsOpen &&
                    (shortcuts.length === 0 ? (
                      <p className="muted small">
                        No cue has a shortcut. Give one in the inspector's Basics, with editing unlocked.
                      </p>
                    ) : (
                      <ul className="shortcut-list" aria-label="Shortcuts">
                        {shortcuts.map(({ key, cue, list: l }) => (
                          <li key={`${key} ${cue.id}`}>
                            <button
                              className={shortcutClashes.has(key) ? "shortcut-item clash" : "shortcut-item"}
                              onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
                              onClick={() => {
                                setListId(l.id);
                                setSelected(cue.id);
                                setPicked([]);
                                anchor.current = cue.id;
                                call(player.standby(l.id, cue.id));
                              }}
                              title={
                                shortcutClashes.has(key)
                                  ? `${keyLabel(key)} starts every cue it's the shortcut of. Click to select this one.`
                                  : "Click to select the cue"
                              }
                            >
                              <kbd>{keyLabel(key)}</kbd>
                              <span className="shortcut-cue">
                                {show.lists.length > 1 && <span className="muted">{l.name || l.id}: </span>}
                                {label(cue, cue.id)}
                              </span>
                              {running.has(cue.id) && <span className="shortcut-running" aria-label="running">●</span>}
                            </button>
                          </li>
                        ))}
                      </ul>
                    ))}
                </div>
              )}
              {layout.logOpen && (
                <Splitter direction="column" panel={logRef} min={MIN_LOG} onSize={(px) => changeLayout({ logHeight: px })} />
              )}
              <div
                className={layout.logOpen ? "side-log" : "side-log folded"}
                ref={logRef}
                style={layout.logOpen ? { height: layout.logHeight } : undefined}
              >
                <div className="panel-bar">
                  <PanelToggle
                    open={layout.logOpen}
                    side="bottom"
                    what="the log"
                    onToggle={() => changeLayout({ logOpen: !layout.logOpen })}
                  />
                  <h2>Log</h2>
                  <div className="spacer" />
                  <button
                    className="log-clear"
                    onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
                    onClick={() => setLog([])}
                    disabled={log.length === 0}
                    title="Clear the log"
                  >
                    Clear
                  </button>
                </div>
                {layout.logOpen && <pre className="log">{log.slice().reverse().join("\n")}</pre>}
              </div>
            </aside>
            </>
            ) : (
              /* Folded: the whole strip is the Show button, its chevron where Hide was. */
              <button
                className="strip-side"
                onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
                onClick={() => changeLayout({ sideOpen: true })}
                aria-expanded={false}
                aria-label="Show Running and Log"
                title="Show Running and Log"
              >
                <span className="panel-toggle as-label">
                  <Chevron side="right" open={false} />
                </span>
                <span className="strip-words">
                  Running &amp; Log
                  {(status?.running ?? []).length > 0 ? ` · ${(status?.running ?? []).length} running` : ""}
                </span>
              </button>
            )}
          </div>
        </main>
      )}

      <div className="notices">
        {notices.map((n) => (
          <div key={n.id} className="notice" onClick={() => setNotices((all) => all.filter((x) => x.id !== n.id))}>
            {n.text}
          </div>
        ))}
      </div>
    </div>
  );
}

/** What the Cue menu adds: type, and the item's text (… when it asks for a file). */
const ADD_KINDS: [string, string][] = [
  ["audio", "Add audio cue…"],
  ["video", "Add video cue…"],
  ["image", "Add image cue…"],
  ["fade", "Add fade cue (of the selected cue)"],
  ["start", "Add start cue (of the selected cue)"],
  ["stop", "Add stop cue (of the selected cue)"],
  ["pause", "Add pause cue (of the selected cue)"],
  ["wait", "Add wait cue"],
  ["memo", "Add memo cue"],
  ["group", "Add group"],
];

/**
 * Where cues dragged (or files dropped) at a point in the window go: the
 * row under it says (its top half: before it; bottom half: after it; a
 * group's lower part: into it); below the last row, the list's end. None
 * elsewhere, or on a cue being moved.
 */
function spotAt(
  listCues: CueRow[],
  moving: string[],
  x: number,
  y: number,
): { spot: Spot | null; over: string | null; at: string } {
  const row = (document.elementFromPoint(x, y) as HTMLElement | null)?.closest("tr[data-cue]") as HTMLElement | null;
  const none = { spot: null, over: null, at: "" };
  if (!row) {
    const body = document.querySelector(".cuelist tbody");
    const last = listCues.filter((c) => c.depth === 0).at(-1);
    if (body && last && y > body.getBoundingClientRect().bottom && !moving.includes(last.id)) {
      return { spot: { after: last.id }, over: listCues.at(-1)?.id ?? null, at: "after" };
    }
    return none;
  }
  const id = row.dataset.cue!;
  const r = row.getBoundingClientRect();
  const part = (y - r.top) / r.height;
  const isGroup = row.dataset.group === "true";
  if (moving.includes(id)) return none;
  if (isGroup && part > 0.35) return { spot: { into: id }, over: id, at: "into" };
  return part < 0.5 ? { spot: { before: id }, over: id, at: "before" } : { spot: { after: id }, over: id, at: "after" };
}

const SHOW_EXTENSIONS = ["yaml", "yml", "json"];

function extensionOf(path: string): string {
  const name = fileName(path);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

function fileName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** A dropped file's cue kind by its extension (audio, video, image), if it's media. */
function mediaKind(path: string): string | null {
  const ext = extensionOf(path);
  for (const [kind, filter] of Object.entries(MEDIA_FILTERS)) if (filter.extensions.includes(ext)) return kind;
  return null;
}

const KIND_WORDS: Record<string, string> = { audio: "a sound", video: "a video", image: "a picture" };

const MEDIA_FILTERS: Record<string, { name: string; extensions: string[] }> = {
  audio: { name: "Sound files", extensions: ["wav", "mp3", "flac", "ogg", "aif", "aiff", "m4a", "aac"] },
  video: { name: "Video files", extensions: ["mp4", "mov", "m4v", "webm", "mkv"] },
  image: { name: "Pictures", extensions: ["png", "jpg", "jpeg", "gif", "webp", "bmp"] },
};

function RunCard({
  run,
  cue,
  call,
  locked,
  onKeep,
}: {
  run: Run;
  cue: CueRow | undefined;
  call: (p: Promise<void>) => void;
  locked: boolean;
  onKeep: (cue: string) => void;
}) {
  const [riding, setRiding] = useState(false);
  const waiting = !run.acting;
  const ridable = run.levels.length > 0;
  const ridden = run.levels.some((l) => l.ridden);
  const fraction = run.duration ? Math.min(1, Math.max(0, run.elapsed / run.duration)) : null;
  return (
    <div className={`run ${run.paused ? "paused" : ""} ${run.stopping ? "stopping" : ""}`}>
      <div className="run-title">{label(cue, run.cue)}</div>
      <div className="bar">
        <div
          className={fraction === null ? "bar-fill endless" : "bar-fill"}
          style={{ width: fraction === null ? "100%" : `${fraction * 100}%` }}
        />
      </div>
      <div className="run-times">
        <span>{waiting ? `pre-wait ${clock(-run.elapsed)}` : clock(run.elapsed)}</span>
        <span>
          {run.paused ? "paused · " : ""}
          {run.stopping ? "stopping · " : ""}
          {run.duration !== null && !waiting ? `−${clock(Math.max(0, run.duration - run.elapsed))}` : ""}
        </span>
      </div>
      <div className="run-buttons">
        {run.paused ? (
          <button onClick={() => call(player.resume(run.cue))}>Resume</button>
        ) : (
          <button onClick={() => call(player.pause(run.cue))}>Pause</button>
        )}
        <button onClick={() => call(player.stop(run.cue))}>Stop</button>
        {ridable && (
          <button
            className={riding ? "quiet pressed" : "quiet"}
            aria-expanded={riding}
            onClick={() => setRiding(!riding)}
            title="Ride this cue's levels live"
          >
            Levels{ridden ? " •" : ""}
          </button>
        )}
      </div>
      {ridable && riding && (
        <Levels
          levels={run.levels}
          locked={locked}
          onRide={(key, db) => call(player.ride(run.cue, key, db))}
          onKeep={() => onKeep(run.cue)}
        />
      )}
    </div>
  );
}
