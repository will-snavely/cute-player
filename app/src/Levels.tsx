// Riding a running cue's levels: faders for its main level and each send
// level. A ride is live only (this playback); Keep stores what's been ridden
// in the cue, as an edit (behind the Edit lock, undone and saved like any).

import { useState } from "react";
import type { Level, LiveLevel } from "./api";

/** The fader's travel in dB; its bottom stop is silence. */
const TOP = 12;
const BOTTOM = -60;
const SILENT = BOTTOM - 0.5;

function toFader(db: Level): number {
  return db === "-inf" ? SILENT : Math.min(TOP, Math.max(SILENT, db));
}

function fromFader(v: number): Level {
  return v <= SILENT ? "-inf" : v;
}

function shown(db: Level): string {
  if (db === "-inf" || db <= -120) return "−∞";
  const r = Math.round(db * 10) / 10;
  return `${r > 0 ? "+" : ""}${r.toFixed(1)}`;
}

export function Levels({
  levels,
  locked,
  onRide,
  onKeep,
}: {
  levels: LiveLevel[];
  /** The Edit lock: rides work anyway (a show control); Keep is an edit. */
  locked: boolean;
  onRide: (key: string, db: Level) => void;
  onKeep: () => void;
}) {
  // The fader being moved: shown as moved, not as the last status had it.
  const [held, setHeld] = useState<{ key: string; db: Level } | null>(null);
  const ridden = levels.some((l) => l.ridden);
  return (
    <div className="levels">
      {levels.map((l) => {
        const db = held?.key === l.key ? held.db : l.db;
        const name = l.output === null ? "Main" : l.output;
        return (
          <label key={l.key} className={l.ridden ? "level ridden" : "level"}>
            <span className="level-name" title={l.output === null ? "The cue's main level" : `Send to ${l.output}`}>
              {name}
            </span>
            <input
              type="range"
              min={SILENT}
              max={TOP}
              step={0.5}
              value={toFader(db)}
              aria-label={`${name} level`}
              onChange={(e) => {
                const next = fromFader(Number(e.target.value));
                setHeld({ key: l.key, db: next });
                onRide(l.key, next);
              }}
              onPointerUp={() => setHeld(null)}
              onBlur={() => setHeld(null)}
            />
            <span className="level-db">{shown(db)}</span>
          </label>
        );
      })}
      <div className="levels-foot">
        <span className="muted">{ridden ? "Ridden: this playback only" : "Ride for this playback"}</span>
        <button
          className="small"
          disabled={!ridden || locked}
          onClick={onKeep}
          title={
            locked
              ? "Unlock editing to keep the ridden levels in the cue"
              : ridden
                ? "Store the ridden levels in the cue (undo with Ctrl+Z; Save writes the file)"
                : "Ride a level first"
          }
        >
          Keep
        </button>
      </div>
    </div>
  );
}
