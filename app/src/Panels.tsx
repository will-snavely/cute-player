// The stage's two panels — the inspector under the cue list, Running & Log on the
// right — keep the size they were dragged to, and fold away to a strip. The layout
// belongs to this computer, like the window, and never to the show.
import { useCallback, useEffect, useRef, useState, type RefObject } from "react";

const LAYOUT_KEY = "cute-player.layout";

export interface Layout {
  /** Running & Log's width, in pixels. */
  sideWidth: number;
  sideOpen: boolean;
  /** The inspector's height, in pixels. */
  bottomHeight: number;
  bottomOpen: boolean;
  /** The Log's height under Running, in pixels. */
  logHeight: number;
  logOpen: boolean;
  /** The cue shortcuts list, between Running and the Log. */
  shortcutsOpen: boolean;
}

export const DEFAULT_LAYOUT: Layout = {
  sideWidth: 308,
  sideOpen: true,
  bottomHeight: 300,
  bottomOpen: true,
  logHeight: 220,
  logOpen: true,
  shortcutsOpen: true,
};

/** The smallest a panel is dragged to; the cue list (and Running) always keep some room (CSS keeps that). */
export const MIN_SIDE = 220;
export const MIN_BOTTOM = 150;
export const MIN_LOG = 90;

function savedLayout(): Layout {
  try {
    const saved = JSON.parse(localStorage.getItem(LAYOUT_KEY) ?? "{}") as Partial<Layout>;
    const num = (v: unknown, d: number, min: number) => (typeof v === "number" && isFinite(v) ? Math.max(min, v) : d);
    const bool = (v: unknown, d: boolean) => (typeof v === "boolean" ? v : d);
    return {
      sideWidth: num(saved.sideWidth, DEFAULT_LAYOUT.sideWidth, MIN_SIDE),
      sideOpen: bool(saved.sideOpen, DEFAULT_LAYOUT.sideOpen),
      bottomHeight: num(saved.bottomHeight, DEFAULT_LAYOUT.bottomHeight, MIN_BOTTOM),
      bottomOpen: bool(saved.bottomOpen, DEFAULT_LAYOUT.bottomOpen),
      logHeight: num(saved.logHeight, DEFAULT_LAYOUT.logHeight, MIN_LOG),
      logOpen: bool(saved.logOpen, DEFAULT_LAYOUT.logOpen),
      shortcutsOpen: bool(saved.shortcutsOpen, DEFAULT_LAYOUT.shortcutsOpen),
    };
  } catch {
    return DEFAULT_LAYOUT;
  }
}

/** The panels' layout, kept on this computer. */
export function useLayout(): [Layout, (change: Partial<Layout>) => void] {
  const [layout, setLayout] = useState(savedLayout);
  useEffect(() => localStorage.setItem(LAYOUT_KEY, JSON.stringify(layout)), [layout]);
  const change = useCallback((c: Partial<Layout>) => setLayout((l) => ({ ...l, ...c })), []);
  return [layout, change];
}

/**
 * A handle between the cue list and a panel. Dragging it sizes the panel, which
 * lies after it (below, or to the right); `panel` is that element, measured when
 * the drag starts, so a size the window cut down starts from what's shown.
 */
export function Splitter({
  direction,
  panel,
  min,
  onSize,
}: {
  /** "row": a vertical handle between side-by-side panes; "column": a horizontal one. */
  direction: "row" | "column";
  panel: RefObject<HTMLElement | null>;
  min: number;
  onSize: (px: number) => void;
}) {
  const start = useRef<{ at: number; size: number } | null>(null);
  const [active, setActive] = useState(false);
  const row = direction === "row";
  return (
    <div
      className={`splitter ${row ? "splitter-row" : "splitter-column"}${active ? " active" : ""}`}
      role="separator"
      aria-orientation={row ? "vertical" : "horizontal"}
      onPointerDown={(e) => {
        const el = panel.current;
        if (e.button !== 0 || !el) return;
        e.preventDefault(); // no text selected, focus stays (Space is GO)
        const box = el.getBoundingClientRect();
        start.current = { at: row ? e.clientX : e.clientY, size: row ? box.width : box.height };
        e.currentTarget.setPointerCapture(e.pointerId);
        setActive(true);
      }}
      onPointerMove={(e) => {
        const s = start.current;
        if (!s) return;
        // The panel is after the handle: moving the handle back grows it.
        const moved = (row ? e.clientX : e.clientY) - s.at;
        onSize(Math.round(Math.max(min, s.size - moved)));
      }}
      onPointerUp={(e) => {
        start.current = null;
        e.currentTarget.releasePointerCapture(e.pointerId);
        setActive(false);
      }}
      onLostPointerCapture={() => {
        start.current = null;
        setActive(false);
      }}
    />
  );
}

/** A chevron pointing the way the panel will go: away when open, back when folded. */
export function Chevron({ side, open }: { side: "right" | "bottom"; open: boolean }) {
  const dir = side === "bottom" ? (open ? "down" : "up") : open ? "right" : "left";
  return (
    <svg className={`chevron chevron-${dir}`} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
      <path d="M3.5 6 8 10.5 12.5 6" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

/** A padlock, shut or open. */
function Padlock({ open }: { open: boolean }) {
  return (
    <svg className="padlock" viewBox="0 0 16 16" width="15" height="15" aria-hidden="true">
      <rect x="3" y="7" width="10" height="7.5" rx="1.5" fill="currentColor" />
      <path
        d={open ? "M5.5 7V4.8a2.5 2.5 0 0 1 4.9-.7" : "M5.5 7V4.8a2.5 2.5 0 0 1 5 0V7"}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
      />
    </svg>
  );
}

/**
 * The Edit lock, one button both ways: shut ("Locked") for the show, open
 * ("Editing") while cues may be changed. Its place never moves.
 */
export function LockToggle({
  unlocked,
  disabled,
  onToggle,
}: {
  unlocked: boolean;
  disabled?: boolean;
  onToggle: () => void;
}) {
  return (
    <button
      className={unlocked ? "lock-toggle unlocked" : "lock-toggle"}
      onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
      onClick={onToggle}
      disabled={disabled}
      aria-pressed={unlocked}
      title={
        unlocked
          ? "Editing: edits apply from each cue's next start. Click to lock."
          : "Locked: click to allow editing cues"
      }
    >
      <Padlock open={unlocked} />
      <span>{unlocked ? "Editing" : "Locked"}</span>
    </button>
  );
}

/**
 * The button that hides or shows a panel. It sits first in the panel's bar,
 * at the same place whether the panel is open or folded.
 */
export function PanelToggle({
  open,
  side,
  what,
  onToggle,
}: {
  open: boolean;
  side: "right" | "bottom";
  what: string;
  onToggle: () => void;
}) {
  return (
    <button
      className="panel-toggle"
      onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
      onClick={onToggle}
      aria-expanded={open}
      aria-label={open ? `Hide ${what}` : `Show ${what}`}
      title={open ? `Hide ${what}` : `Show ${what}`}
    >
      <Chevron side={side} open={open} />
    </button>
  );
}
