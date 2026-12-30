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

export const DEFAULT_LAYOUT: Layout = { sideWidth: 308, sideOpen: true, bottomHeight: 280, bottomOpen: true };

/** The smallest a panel is dragged to; the cue list always keeps as much (CSS keeps that). */
export const MIN_SIDE = 220;
export const MIN_BOTTOM = 120;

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

/** The chevron in an open panel's header that folds it to a strip (the strip opens it). */
export function FoldButton({
  side,
  what,
  onFold,
}: {
  /** Where the panel is: the chevron points the way it folds. */
  side: "right" | "bottom";
  what: string;
  onFold: () => void;
}) {
  return (
    <button
      className="fold"
      onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
      onClick={onFold}
      aria-label={`Hide ${what}`}
      title={`Hide ${what}`}
    >
      {side === "right" ? "▸" : "▾"}
    </button>
  );
}
