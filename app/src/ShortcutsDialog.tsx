// Help → Keyboard shortcuts: every key the player answers, in one place
// (the hint line by the GO button used to carry the first few).

const GROUPS: { title: string; note?: string; keys: [string, string][] }[] = [
  {
    title: "Running the show",
    keys: [
      ["Space", "GO: start the standby cue"],
      ["Esc", "Stop all (fading out where cues fade); press again to stop at once"],
      ["↑  ↓", "Stand by the cue above or below"],
      ["Click a cue", "Stand it by"],
      ["A cue's shortcut", "Start that cue (the standby stays); listed under Shortcuts, set in the inspector"],
    ],
  },
  {
    title: "Show",
    keys: [
      ["Ctrl+O", "Open a show"],
      ["Ctrl+S", "Save"],
      ["Ctrl+Z", "Undo"],
      ["Ctrl+Shift+Z  or  Ctrl+Y", "Redo"],
    ],
  },
  {
    title: "Editing",
    note: "With editing unlocked (the lock in the inspector's bar, or Edit → Unlock editing).",
    keys: [
      ["Ctrl+click", "Add a cue to the selection, or take it out"],
      ["Shift+click  or  Shift+↑ ↓", "Select a run of cues"],
      ["Ctrl+A", "Select every cue in the list"],
      ["Alt+↑  Alt+↓", "Move the selected cues up or down"],
      ["Drag a cue", "Move it (and the others selected with it)"],
      ["Ctrl+D", "Duplicate the selected cues"],
      ["Right-click a cue", "Duplicate, group, ungroup or delete it (and the others selected)"],
      ["Ctrl+G", "Group the selected cues"],
      ["Ctrl+Shift+G", "Ungroup"],
      ["Delete", "Delete the selected cues"],
      ["Double-click a list's tab", "Rename the list"],
      ["Double-click a cell", "Type a cue's number, name, waits or length there"],
      ["+=3  -=3", "In a number field or cell: change each cue from its own value"],
      ["Tab  Shift+Tab", "In a cell: keep what's typed and go to the next (or last) cell"],
      ["Enter", "In a field: keep what's typed (leaving the field does too)"],
    ],
  },
];

export function ShortcutsDialog({ onClose }: { onClose: () => void }) {
  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="dialog shortcuts" role="dialog" aria-labelledby="shortcuts-title">
        <h2 id="shortcuts-title">Keyboard shortcuts</h2>
        {GROUPS.map((g) => (
          <div key={g.title} className="shortcut-group">
            <h3>{g.title}</h3>
            {g.note && <p className="muted small">{g.note}</p>}
            <table>
              <tbody>
                {g.keys.map(([keys, what]) => (
                  <tr key={keys}>
                    <th>
                      {keys.split(/\s{2}/).map((k, i) =>
                        k === "or" ? (
                          <span key={i} className="muted">
                            {" or "}
                          </span>
                        ) : (
                          <kbd key={i}>{k}</kbd>
                        ),
                      )}
                    </th>
                    <td>{what}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ))}
        <p className="muted small">Esc stops the show from anywhere, even here: close this with the button.</p>
        <div className="dialog-buttons">
          <button className="primary" onClick={onClose}>
            Close
          </button>
        </div>
      </section>
    </div>
  );
}
