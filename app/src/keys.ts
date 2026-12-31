// Cue shortcuts: a key press as cute names it (its hotkey triggers:
// "shift+t", "f5", "ctrl+1"), which keys the player keeps for itself, and
// how to show a key ("Shift+T").

/** While the inspector waits for a shortcut to be pressed: the player's own keys
 * (Space for GO...) hold off, except Esc, which stops all from anywhere. */
export const keyCapture = { active: false };

const MODIFIER_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "AltGraph", "CapsLock", "OS", "Hyper", "Super"]);

const NAMED: Record<string, string> = {
  Space: "space",
  Enter: "return",
  NumpadEnter: "return",
  Tab: "tab",
  Escape: "escape",
  Delete: "delete",
  Backspace: "backspace",
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
  Home: "home",
  End: "end",
  PageUp: "pageup",
  PageDown: "pagedown",
  NumpadAdd: "plus",
};

/** A key press as cute names it (modifiers ctrl, alt, shift, cmd in that
 * order, then the key), or null for a modifier alone or a key cute can't name. */
export function keyName(e: KeyboardEvent): string | null {
  if (MODIFIER_KEYS.has(e.key)) return null;
  let base: string | null = null;
  const code = e.code;
  if (/^Key[A-Z]$/.test(code)) base = code.slice(3).toLowerCase();
  else if (/^(Digit|Numpad)[0-9]$/.test(code)) base = code.slice(-1);
  else if (/^F([1-9]|1[0-9]|20)$/.test(code)) base = code.toLowerCase();
  else if (NAMED[code]) base = NAMED[code];
  else if (e.key.length === 1) base = e.key === "+" ? "plus" : e.key.toLowerCase();
  if (!base) return null;
  const mods = [e.ctrlKey && "ctrl", e.altKey && "alt", e.shiftKey && "shift", e.metaKey && "cmd"].filter(
    Boolean,
  ) as string[];
  return [...mods, base].join("+");
}

const OWN_BARE: Record<string, string> = {
  space: "GO",
  escape: "stop all",
  up: "moving the standby",
  down: "moving the standby",
  left: "moving in fields",
  right: "moving in fields",
  delete: "deleting cues",
  backspace: "deleting text",
  tab: "moving between fields",
  return: "keeping what's typed",
  enter: "keeping what's typed",
};

const OWN_CTRL: Record<string, string> = {
  o: "Open",
  s: "Save",
  z: "Undo",
  y: "Redo",
  d: "Duplicate",
  g: "Group",
  a: "Select all",
  r: "nothing: it would reload the window",
};

/** Why a key can't be a cue's shortcut (the player uses it), or null if it can. */
export function playerKey(name: string): string | null {
  const parts = name.split("+");
  const base = parts[parts.length - 1];
  const mods = parts.slice(0, -1);
  if (OWN_BARE[base]) return `${keyLabel(name)} is the player's own key (${OWN_BARE[base]}).`;
  if ((mods.includes("ctrl") || mods.includes("cmd")) && OWN_CTRL[base])
    return `${keyLabel(name)} is the player's own key (${OWN_CTRL[base]}).`;
  return null;
}

const NAMED_LABELS: Record<string, string> = {
  space: "Space",
  return: "Return",
  enter: "Enter",
  tab: "Tab",
  escape: "Esc",
  delete: "Delete",
  backspace: "Backspace",
  plus: "+",
  up: "↑",
  down: "↓",
  left: "←",
  right: "→",
  home: "Home",
  end: "End",
  pageup: "Page Up",
  pagedown: "Page Down",
};

/** A key as shown: "shift+t" -> "Shift+T", "f5" -> "F5". */
export function keyLabel(name: string): string {
  return name
    .split("+")
    .map((p, i, all) => {
      if (i < all.length - 1) return { ctrl: "Ctrl", alt: "Alt", shift: "Shift", cmd: "Cmd" }[p] ?? p;
      if (NAMED_LABELS[p]) return NAMED_LABELS[p];
      if (/^f\d+$/.test(p)) return p.toUpperCase();
      return p.length === 1 ? p.toUpperCase() : p;
    })
    .join("+");
}
