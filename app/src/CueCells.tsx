// Editing in the cue list itself (unlocked): double-click a cell for a text
// box, or pick a continue mode from the cell's menu. What changes is a field
// of the cue, as the inspector would change it.
import { useEffect, useRef, useState } from "react";
import type { Continue, CueRow } from "./api";
import type { ColumnId } from "./Columns";
import { durationValue, secondsText } from "./Inspector";

/** Which columns a double-click edits, for a cue of this kind. */
export function editableColumn(col: ColumnId, cue: CueRow): boolean {
  switch (col) {
    case "number":
    case "name":
    case "pre":
    case "post":
      return true;
    case "length":
      // Media lengths come from the file; a wait's or a fade's is its own.
      return cue.kind === "wait" || cue.kind === "fade";
    default:
      return false;
  }
}

/** What a column edits: the cue's field, the text it shows to start with, and the value typed text makes. */
export function cellField(col: ColumnId, cue: CueRow): { path: string[]; text: string; value: (t: string) => unknown } {
  switch (col) {
    case "number":
      return { path: ["number"], text: cue.number, value: (t) => (t.trim() === "" ? null : t.trim()) };
    case "name":
      return { path: ["name"], text: cue.name, value: (t) => (t.trim() === "" ? null : t) };
    case "pre":
      return { path: ["pre_wait"], text: secondsText(cue.pre_wait), value: durationValue };
    case "post":
      return { path: ["post_wait"], text: secondsText(cue.post_wait), value: durationValue };
    default:
      return { path: ["duration"], text: secondsText(cue.duration ?? 0), value: durationValue };
  }
}

/** Whether an edit made on one cue's row also goes to the other cues selected with it. */
export function sharedColumn(col: ColumnId | "continue"): boolean {
  // A number or a name is the cue's own: the same on several makes no sense.
  return col !== "number" && col !== "name";
}

/**
 * A cell's text box, open: Enter or leaving it keeps what's typed; Tab keeps
 * it and goes on to the row's next editable cell (Shift+Tab, back).
 */
export function CellEditor({
  text,
  label,
  numeric,
  onCommit,
  onClose,
  onTab,
}: {
  text: string;
  label: string;
  numeric?: boolean;
  onCommit: (text: string) => void;
  onClose: () => void;
  onTab: (back: boolean) => void;
}) {
  const [value, setValue] = useState(text);
  const done = useRef(false);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);
  const finish = (then?: () => void) => {
    if (done.current) return;
    done.current = true;
    if (value !== text) onCommit(value);
    if (then) then();
    else onClose();
  };
  return (
    <input
      ref={input}
      className={numeric ? "cell-input num" : "cell-input"}
      aria-label={label}
      value={value}
      title={numeric ? "Seconds, or 500ms, 1:23.5; blank removes it" : undefined}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish()}
      // The row's own mouse handling (stand by, drag) isn't for the box.
      onMouseDown={(e) => e.stopPropagation()}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          finish();
        } else if (e.key === "Tab") {
          e.preventDefault();
          finish(() => onTab(e.shiftKey));
        } else if (e.key === "Escape") {
          // Esc stops the show (from anywhere); here it also leaves the box unchanged.
          done.current = true;
          onClose();
        }
      }}
    />
  );
}

// As the cell reads locked; "none" shows a dash so the menu has something to click.
const CONTINUE_CHOICES: [Continue, string][] = [
  ["none", "—"],
  ["auto_continue", "→ continue"],
  ["auto_follow", "↓ follow"],
];

/** The Continue cell, unlocked: reads as text, a menu when clicked. */
export function ContinueSelect({ value, onChange }: { value: Continue; onChange: (v: Continue) => void }) {
  return (
    <select
      className={value === "none" ? "cell-select none" : "cell-select"}
      aria-label="Continue"
      value={value}
      title="Continue mode"
      onMouseDown={(e) => e.stopPropagation()}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onChange={(e) => {
        onChange(e.target.value as Continue);
        // Back to the show's keys: Space is GO again, not this menu.
        e.currentTarget.blur();
      }}
    >
      {CONTINUE_CHOICES.map(([v, text]) => (
        <option key={v} value={v}>
          {text}
        </option>
      ))}
    </select>
  );
}
