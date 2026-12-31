// Right-click a cue: what the Cue menu does to the selected cues (duplicate,
// group, ungroup, delete), where the mouse is. Kept small: adding cues and
// lists stays in the Cue menu.

import { useEffect, useRef } from "react";

export interface CueMenuItem {
  label: string;
  shortcut?: string;
  title?: string;
  disabled?: boolean;
  onSelect: () => void;
  /** A line above it. */
  separated?: boolean;
}

export function CueMenu({
  at,
  note,
  items,
  onClose,
}: {
  at: { x: number; y: number };
  /** Why the items are off (locked, running), shown above them. */
  note?: string;
  items: CueMenuItem[];
  onClose: () => void;
}) {
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const away = (e: MouseEvent) => {
      if (!menu.current?.contains(e.target as Node)) onClose();
    };
    window.addEventListener("mousedown", away);
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("mousedown", away);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);
  // Kept inside the window.
  const left = Math.min(at.x, window.innerWidth - 240);
  const top = Math.min(at.y, window.innerHeight - (items.length * 32 + (note ? 60 : 16)));
  return (
    <div
      ref={menu}
      className="context-menu cue-menu"
      role="menu"
      aria-label="Cue"
      style={{ left, top }}
      onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
      onContextMenu={(e) => e.preventDefault()}
    >
      {note && <div className="context-note">{note}</div>}
      {items.map((item) => (
        <div key={item.label}>
          {item.separated && <div className="context-separator" />}
          <button
            role="menuitem"
            className="context-item"
            disabled={item.disabled}
            title={item.title}
            onClick={() => {
              onClose();
              item.onSelect();
            }}
          >
            <span className="context-label">{item.label}</span>
            {item.shortcut && <span className="context-shortcut">{item.shortcut}</span>}
          </button>
        </div>
      ))}
    </div>
  );
}
