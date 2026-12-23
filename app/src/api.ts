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
}

export interface CueListView {
  id: string;
  name: string;
  cues: CueRow[];
}

export interface ShowView {
  title: string;
  path: string;
  device: string;
  rate: number;
  channels: number;
  lists: CueListView[];
  warnings: string[];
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
}

export interface Status {
  now: number;
  playheads: [string, string | null][];
  running: Run[];
}

export interface CueEvent {
  at: number;
  cue: string | null;
  list: string | null;
  kind: "start" | "action" | "end" | "stopped" | "paused" | "resumed" | "playhead";
}

export interface Device {
  name: string;
  channels: number;
  rate: number;
  default: boolean;
}

export const player = {
  open: (path: string, device?: string | null) => invoke<ShowView>("open_show", { path, device: device ?? null }),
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
};

export function onStatus(f: (s: Status) => void): Promise<UnlistenFn> {
  return listen<Status>("status", (e) => f(e.payload));
}

export function onCueEvent(f: (e: CueEvent) => void): Promise<UnlistenFn> {
  return listen<CueEvent>("cue-event", (e) => f(e.payload));
}

export function onError(f: (message: string) => void): Promise<UnlistenFn> {
  return listen<string>("player-error", (e) => f(e.payload));
}
