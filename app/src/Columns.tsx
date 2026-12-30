// The cue list's columns: which show, and how wide. Right-click the header for
// the checklist; drag a header's right edge to size it. Name takes what's left
// and always shows. Kept on this computer, like the panel layout.
import { useCallback, useEffect, useRef, useState } from "react";

const COLUMNS_KEY = "cute-player.columns";

export type ColumnId = "number" | "name" | "type" | "target" | "pre" | "length" | "post" | "continue";

export interface Column {
  id: ColumnId;
  label: string;
  /** Pixels; none for Name, which takes the rest. */
  width?: number;
  num?: boolean;
}

export const COLUMNS: Column[] = [
  { id: "number", label: "#", width: 52 },
  { id: "name", label: "Name" },
  { id: "type", label: "Type", width: 80 },
  { id: "target", label: "Target", width: 120 },
  { id: "pre", label: "Pre", width: 64, num: true },
  { id: "length", label: "Length", width: 72, num: true },
  { id: "post", label: "Post", width: 64, num: true },
  { id: "continue", label: "Continue", width: 96 },
];

/** Name keeps at least this much before the list scrolls sideways. */
export const NAME_MIN = 140;
/** The play/standby mark's column. */
export const MARK_WIDTH = 32;
const MIN_WIDTH = 40;

export interface Columns {
  hidden: ColumnId[];
  widths: Partial<Record<ColumnId, number>>;
}

function savedColumns(): Columns {
  try {
    const saved = JSON.parse(localStorage.getItem(COLUMNS_KEY) ?? "{}") as Partial<Columns>;
    const known = new Set(COLUMNS.map((c) => c.id));
    const hidden = Array.isArray(saved.hidden)
      ? saved.hidden.filter((id): id is ColumnId => known.has(id) && id !== "name")
      : [];
    const widths: Columns["widths"] = {};
    for (const [id, w] of Object.entries(saved.widths ?? {})) {
      if (known.has(id as ColumnId) && typeof w === "number" && isFinite(w)) {
        widths[id as ColumnId] = Math.max(MIN_WIDTH, w);
      }
    }
    return { hidden, widths };
  } catch {
    return { hidden: [], widths: {} };
  }
}

/** The columns' state, kept on this computer, and what changes it. */
export function useColumns() {
  const [cols, setCols] = useState(savedColumns);
  useEffect(() => localStorage.setItem(COLUMNS_KEY, JSON.stringify(cols)), [cols]);
  const toggle = useCallback(
    (id: ColumnId) =>
      setCols((c) => ({
        ...c,
        hidden: c.hidden.includes(id) ? c.hidden.filter((h) => h !== id) : [...c.hidden, id],
      })),
    [],
  );
  const resize = useCallback((id: ColumnId, px: number) => setCols((c) => ({ ...c, widths: { ...c.widths, [id]: px } })), []);
  const reset = useCallback(() => setCols({ hidden: [], widths: {} }), []);
  const shown = COLUMNS.filter((c) => !cols.hidden.includes(c.id));
  const widthOf = (c: Column) => cols.widths[c.id] ?? c.width ?? 0;
  /** What the table needs before Name would shrink past its least: below it, the list scrolls sideways. */
  const minWidth = MARK_WIDTH + NAME_MIN + shown.reduce((sum, c) => sum + widthOf(c), 0);
  return { cols, shown, widthOf, minWidth, toggle, resize, reset };
}

/**
 * The handle on a header's right edge: drag to move that edge. On a sized
 * column it sizes that column (Name, which takes the rest, gives or takes the
 * difference). On Name (`boundary`) it moves the line between Name and the
 * column after it: `width` is that column's, which shrinks as Name grows,
 * and Name stops at its least.
 */
export function ColumnHandle({
  width,
  onSize,
  boundary = false,
}: {
  width: number;
  onSize: (px: number) => void;
  boundary?: boolean;
}) {
  const start = useRef<{ x: number; width: number; max: number } | null>(null);
  const [active, setActive] = useState(false);
  return (
    <span
      className={active ? "col-handle active" : "col-handle"}
      role="separator"
      aria-orientation="vertical"
      onClick={(e) => e.stopPropagation()}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.stopPropagation();
        // On Name, the next column can grow only by what Name has above its least.
        const name = e.currentTarget.parentElement?.getBoundingClientRect().width ?? NAME_MIN;
        const max = boundary ? width + Math.max(0, name - NAME_MIN) : Infinity;
        start.current = { x: e.clientX, width, max };
        e.currentTarget.setPointerCapture(e.pointerId);
        setActive(true);
      }}
      onPointerMove={(e) => {
        const s = start.current;
        if (!s) return;
        const moved = e.clientX - s.x;
        const next = boundary ? s.width - moved : s.width + moved;
        onSize(Math.round(Math.min(s.max, Math.max(MIN_WIDTH, next))));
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

/** The header's right-click menu: a checklist of columns, and Reset. */
export function ColumnsMenu({
  at,
  hidden,
  onToggle,
  onReset,
  onClose,
}: {
  at: { x: number; y: number };
  hidden: ColumnId[];
  onToggle: (id: ColumnId) => void;
  onReset: () => void;
  onClose: () => void;
}) {
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const away = (e: MouseEvent) => {
      if (!menu.current?.contains(e.target as Node)) onClose();
    };
    window.addEventListener("mousedown", away);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("mousedown", away);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);
  // Kept inside the window.
  const left = Math.min(at.x, window.innerWidth - 200);
  const top = Math.min(at.y, window.innerHeight - 320);
  return (
    <div
      ref={menu}
      className="context-menu"
      role="menu"
      aria-label="Columns"
      style={{ left, top }}
      onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
    >
      <div className="context-title">Columns</div>
      {COLUMNS.map((c) => {
        const on = !hidden.includes(c.id);
        const fixed = c.id === "name";
        return (
          <button
            key={c.id}
            role="menuitemcheckbox"
            aria-checked={on}
            className="context-item"
            disabled={fixed}
            title={fixed ? "Name always shows" : undefined}
            onClick={() => onToggle(c.id)}
          >
            <span className="context-check">{on ? "✓" : ""}</span>
            {c.id === "number" ? "Number (#)" : c.label}
          </button>
        );
      })}
      <div className="context-separator" />
      <button
        role="menuitem"
        className="context-item"
        onClick={() => {
          onReset();
          onClose();
        }}
      >
        <span className="context-check" />
        Reset columns
      </button>
    </div>
  );
}
