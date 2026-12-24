// The display patch: where each of the show's video displays shows on this
// computer: full screen on a monitor, in a window, or not at all. Applies
// at once, even mid-show (windows move); saved for the show here.
import { useMemo, useState } from "react";
import type { DisplayPatch, DisplayPatchView, DisplaySlotView, MonitorInfo, Placement } from "./api";

/** "window", "off", "m:<index>" (a connected monitor) or "missing" (the saved one, not connected). */
type Choice = string;

function initial(d: DisplaySlotView): Choice {
  if (d.missing) return "missing";
  if (d.show === "monitor" && d.monitor !== null) return `m:${d.monitor}`;
  return d.show;
}

function monitorLabel(m: MonitorInfo) {
  return `${m.number}: ${m.name || "monitor"} · ${m.width}×${m.height}${m.primary ? " · primary" : ""}`;
}

function shape(w: number, h: number) {
  return w / Math.max(1, h);
}

export function DisplayPatchDialog({
  title,
  view,
  onCancel,
  onApply,
  onIdentify,
}: {
  title: string;
  view: DisplayPatchView;
  onCancel: () => void;
  /** null: forget the saved patch and place displays by the show's monitor names. */
  onApply: (patch: DisplayPatch | null) => void;
  onIdentify: () => void;
}) {
  const [choices, setChoices] = useState<Record<string, Choice>>(() =>
    Object.fromEntries(view.displays.map((d) => [d.id, initial(d)])),
  );

  const notes = useMemo(() => {
    const out = new Map<string, { text: string; problem: boolean }>();
    for (const d of view.displays) {
      const c = choices[d.id];
      if (c === "missing") {
        out.set(d.id, { text: `“${d.missing?.name}” isn't connected: it will show in a window`, problem: true });
        continue;
      }
      if (!c.startsWith("m:")) continue;
      const m = view.monitors[Number(c.slice(2))];
      const other = view.displays.find((o) => o.id !== d.id && choices[o.id] === c);
      if (other) {
        out.set(d.id, { text: `shares monitor ${m.number} with ${other.id === "preview" ? "the preview" : `"${other.id}"`}`, problem: true });
      } else if (Math.abs(shape(m.width, m.height) - shape(d.width, d.height)) > 0.01) {
        out.set(d.id, { text: `monitor is ${m.width}×${m.height}: the picture is fitted, with bars`, problem: false });
      }
    }
    return out;
  }, [choices, view]);

  const apply = () => {
    const displays: Record<string, Placement> = {};
    for (const d of view.displays) {
      const c = choices[d.id];
      if (c === "window" || c === "off") displays[d.id] = { show: c };
      else if (c === "missing" && d.missing) displays[d.id] = { show: "monitor", monitor: d.missing };
      else if (c.startsWith("m:")) {
        const m = view.monitors[Number(c.slice(2))];
        displays[d.id] = { show: "monitor", monitor: { name: m.name, x: m.x, y: m.y, width: m.width, height: m.height } };
      }
    }
    onApply({ displays });
  };

  return (
    <div className="overlay">
      <section className="dialog patch" role="dialog" aria-labelledby="display-patch-title">
        <h2 id="display-patch-title">Display patch</h2>
        <p className="muted small">
          Where <strong>{title || "this show"}</strong>'s video displays show on this computer. Applies at once, even
          during the show; saved for this show here. The show file doesn't change.
        </p>

        <div className="patch-monitors">
          <span>Monitors</span>
          <ul>
            {view.monitors.map((m) => (
              <li key={m.number}>{monitorLabel(m)}</li>
            ))}
            {view.monitors.length === 0 && <li className="muted">None found</li>}
          </ul>
          <button onClick={onIdentify} title="Show each monitor's number on it">
            Identify
          </button>
        </div>

        <table className="patch-table">
          <thead>
            <tr>
              <th>Display in the show</th>
              <th className="num">Picture</th>
              <th>Shows on</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {view.displays.map((d) => {
              const note = notes.get(d.id);
              return (
                <tr key={d.id} className={choices[d.id] === "off" ? "off" : ""}>
                  <td>
                    <strong>{d.id === "preview" ? "Video preview" : d.id}</strong>
                    <div className="muted small">
                      {d.id === "preview"
                        ? "the show names no displays"
                        : d.name
                          ? `made for “${d.name}”${d.named_connected ? " · connected" : " · not connected here"}`
                          : `stage “${d.stage}”`}
                    </div>
                  </td>
                  <td className="num">
                    {d.width}×{d.height}
                  </td>
                  <td>
                    <select
                      value={choices[d.id]}
                      onChange={(e) => {
                        const value = e.currentTarget.value;
                        setChoices((all) => ({ ...all, [d.id]: value }));
                      }}
                      aria-label={`Where ${d.id} shows`}
                    >
                      {view.monitors.map((m, i) => (
                        <option key={m.number} value={`m:${i}`}>
                          Full screen on {monitorLabel(m)}
                        </option>
                      ))}
                      {d.missing && <option value="missing">{d.missing.name} (not connected)</option>}
                      <option value="window">A window</option>
                      <option value="off">Off</option>
                    </select>
                  </td>
                  <td className={note?.problem ? "problem" : "muted"}>{note?.text ?? ""}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
        <div className="dialog-buttons">
          {view.saved && (
            <button
              onClick={() => onApply(null)}
              title="Forget this show's display patch: displays named after a monitor fill it, the others get windows"
            >
              Use the show's names
            </button>
          )}
          <span className="spacer" />
          <button onClick={onCancel}>Cancel</button>
          <button className="primary" onClick={apply}>
            Apply
          </button>
        </div>
      </section>
    </div>
  );
}
