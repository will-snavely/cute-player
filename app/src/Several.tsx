// Editing several cues at once: the inspector shows what the selected cues
// share (a value they differ in reads "Mixed"), and a change goes to them
// all as one undo. Typed "+=3" or "-=1.5" changes each cue from its own
// value instead (in the cue list's cells too).
import { createContext, useContext } from "react";
import type { CueDetail } from "./api";

/** Left out of a change: a cue with no value of its own to change. */
export const KEEP = Symbol("keep");

/** The cues the inspector shows: one, or several selected together. */
export interface Cues {
  details: CueDetail[];
  /** Set a field of each cue to its own value (one undo); KEEP leaves a cue out. */
  each: (path: string[], value: (d: CueDetail) => unknown) => Promise<boolean>;
}

export const CuesContext = createContext<Cues | null>(null);

export function useCues(): Cues {
  const cues = useContext(CuesContext);
  if (!cues) throw new Error("useCues outside the inspector");
  return cues;
}

/** Whether the cues differ in what `read` gives them (then it shows as Mixed). */
export function differ<T>(details: CueDetail[], read: (d: CueDetail) => T): boolean {
  if (details.length < 2) return false;
  const first = JSON.stringify(read(details[0]));
  return details.some((d) => JSON.stringify(read(d)) !== first);
}

/** Whether every cue has what `read` gives (a part such as playback). */
export function all(details: CueDetail[], read: (d: CueDetail) => unknown): boolean {
  return details.every((d) => read(d) !== null && read(d) !== undefined);
}

/**
 * A change typed as "+=3" or "-= 1.5": the amount to add to each cue's own
 * value. null: the text isn't a change (it sets the value); undefined: it is
 * one, but the amount isn't readable.
 */
export function relative(text: string, amount: (t: string) => number | undefined): number | null | undefined {
  const m = /^\s*([+-])=\s*(.*)$/.exec(text);
  if (!m) return null;
  const n = amount(m[2]);
  if (n === undefined) return undefined;
  return m[1] === "-" ? -n : n;
}

/** An amount of time in a change: 2, 1.5s, 500ms, 1:23.5. */
export function seconds(text: string): number | undefined {
  const t = text.trim().toLowerCase();
  let m = /^(\d+(?:\.\d+)?|\.\d+)\s*ms$/.exec(t);
  if (m) return Number(m[1]) / 1000;
  m = /^(\d+(?:\.\d+)?|\.\d+)\s*s?$/.exec(t);
  if (m) return Number(m[1]);
  m = /^(\d+):(\d+(?:\.\d+)?)$/.exec(t);
  if (m) return Number(m[1]) * 60 + Number(m[2]);
  return undefined;
}

/** A plain amount in a change (dB allowed after it, for levels). */
export function amount(text: string): number | undefined {
  const t = text.trim().toLowerCase().replace(/\s*db$/, "");
  if (t === "") return undefined;
  const n = Number(t);
  return Number.isFinite(n) && n >= 0 ? n : undefined;
}

export interface Limits {
  min?: number;
  max?: number;
  integer?: boolean;
}

/** A value changed by `by`, kept within its limits (to a thousandth). */
export function changed(value: number, by: number, limits: Limits): number {
  let v = value + by;
  if (limits.integer) v = Math.round(v);
  if (limits.min !== undefined) v = Math.max(limits.min, v);
  if (limits.max !== undefined) v = Math.min(limits.max, v);
  return Math.round(v * 1000) / 1000;
}

/** The fields' limits for a change, so += and -= stay in what the show file allows. */
export const LIMITS: Record<string, Limits> = {
  time: { min: 0 },
  level: { max: 24 },
  rate: { min: 0.01, max: 100 },
  play_count: { min: 1, integer: true },
  opacity: { min: 0, max: 100 },
  layer: { min: 0, max: 1000, integer: true },
  any: {},
};
