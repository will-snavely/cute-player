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
}

export const DEFAULT_LAYOUT: Layout = { sideWidth: 308, sideOpen: true, bottomHeight: 300, bottomOpen: true };

/** The smallest a panel is dragged to; the cue list always keeps as much (CSS keeps that). */
export const MIN_SIDE = 220;
export const MIN_BOTTOM = 150;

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
