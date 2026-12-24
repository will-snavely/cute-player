// A small menu bar: click a menu to open it; while one is open, pointing at
// another opens that one. Clicking an item, clicking elsewhere or Esc closes it.
// (Space still means GO: the app takes it before menus see it.)
import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";

interface Bar {
  open: string | null;
  setOpen: (name: string | null) => void;
}

const BarContext = createContext<Bar>({ open: null, setOpen: () => {} });

export function MenuBar({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState<string | null>(null);
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(null);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(null); // stop all still happens too
    };
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", key);
    window.addEventListener("blur", () => setOpen(null), { once: true });
    return () => {
      window.removeEventListener("mousedown", away);
      window.removeEventListener("keydown", key);
    };
  }, [open]);
  return (
    <nav className="menubar" ref={ref}>
      <BarContext.Provider value={{ open, setOpen }}>{children}</BarContext.Provider>
    </nav>
  );
}

export function Menu({ name, onOpen, children }: { name: string; onOpen?: () => void; children: ReactNode }) {
  const { open, setOpen } = useContext(BarContext);
  const isOpen = open === name;
  useEffect(() => {
    if (isOpen) onOpen?.();
    // Only when it opens: onOpen may be a new function each render.
  }, [isOpen]);
  return (
    <div className={isOpen ? "menu open" : "menu"}>
      <button
        className="menu-title"
        aria-haspopup="menu"
        aria-expanded={isOpen}
        onMouseDown={(e) => {
          e.preventDefault(); // keep focus off the button: Space stays GO
          setOpen(isOpen ? null : name);
        }}
        onMouseEnter={() => open && !isOpen && setOpen(name)}
      >
        {name}
      </button>
      {isOpen && (
        <div className="menu-items" role="menu">
          {children}
        </div>
      )}
    </div>
  );
}

export function MenuItem({
  onSelect,
  disabled,
  checked,
  shortcut,
  title,
  children,
}: {
  onSelect: () => void;
  disabled?: boolean;
  /** Shows a check mark (true) or a space for one (false); undefined: neither. */
  checked?: boolean;
  shortcut?: string;
  title?: string;
  children: ReactNode;
}) {
  const { setOpen } = useContext(BarContext);
  return (
    <button
      className="menu-item"
      role={checked === undefined ? "menuitem" : "menuitemradio"}
      aria-checked={checked}
      disabled={disabled}
      title={title}
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => {
        setOpen(null);
        onSelect();
      }}
    >
      {checked !== undefined && <span className="menu-check">{checked ? "✓" : ""}</span>}
      <span className="menu-label">{children}</span>
      {shortcut && <span className="menu-shortcut">{shortcut}</span>}
    </button>
  );
}

export function MenuSeparator() {
  return <div className="menu-separator" role="separator" />;
}

/** A line of information or a heading inside a menu. */
export function MenuNote({ children, heading }: { children: ReactNode; heading?: boolean }) {
  return <div className={heading ? "menu-note heading" : "menu-note"}>{children}</div>;
}
