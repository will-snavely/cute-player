// The device patch: which interface plays the show, and where each of the
// show's audio devices lands on it. One interface for now: every device the
// show names plays on it, each from a chosen first channel (or not at all).
import { useMemo, useState } from "react";
import type { Device, Patch, ShowView, SlotView } from "./api";

type Row = SlotView;

export function PatchDialog({
  show,
  devices,
  onCancel,
  onApply,
}: {
  show: ShowView;
  devices: Device[];
  onCancel: () => void;
  onApply: (patch: Patch) => void;
}) {
  const [device, setDevice] = useState<string | null>(show.patch.device);
  const [rows, setRows] = useState<Row[]>(() => show.patch.slots.map((s) => ({ ...s })));
  const defaultDevice = devices.find((d) => d.default);
  const chosen = device === null ? defaultDevice : devices.find((d) => d.name === device);
  // The interface's channels: from the list, or (if it's what plays now) the open show's.
  const channels = chosen?.channels ?? (device === show.patch.device ? show.channels : null);

  const set = (id: string, change: Partial<Pick<Row, "play" | "first_channel">>) =>
    setRows((all) => all.map((r) => (r.id === id ? { ...r, ...change } : r)));

  /** Problems per row: past the interface's channels, or on the same channels as another. */
  const problems = useMemo(() => {
    const out = new Map<string, string>();
    const playing = rows.filter((r) => r.play && r.needs > 0);
    for (const r of playing) {
      const last = r.first_channel + r.needs - 1;
      if (channels !== null && last > channels) {
        out.set(r.id, `needs channels ${r.first_channel}–${last}; the interface has ${channels}`);
        continue;
      }
      const other = playing.find(
        (o) => o.id !== r.id && r.first_channel <= o.first_channel + o.needs - 1 && o.first_channel <= last,
      );
      if (other) out.set(r.id, `shares channels with ${other.id ? `"${other.id}"` : "the show's outputs"}`);
    }
    return out;
  }, [rows, channels]);

  const apply = () =>
    onApply({
      device,
      slots: Object.fromEntries(rows.map((r) => [r.id, { play: r.play, first_channel: r.first_channel }])),
    });

  const implicit = rows.length === 1 && rows[0].id === "";

  return (
    <div className="overlay">
      <section className="dialog patch" role="dialog" aria-labelledby="patch-title">
        <h2 id="patch-title">Device patch</h2>
        <p className="muted small">
          Where <strong>{show.title || "this show"}</strong> plays on this computer. Saved for this show here; the show
          file doesn't change.
        </p>

        <label className="patch-interface">
          <span>Interface</span>
          <select value={device ?? ""} onChange={(e) => setDevice(e.currentTarget.value || null)}>
            <option value="">System default{defaultDevice ? ` (${defaultDevice.name})` : ""}</option>
            {devices.map((d) => (
              <option key={d.name} value={d.name}>
                {d.name} · {d.channels} ch
              </option>
            ))}
            {device && !devices.some((d) => d.name === device) && (
              <option value={device}>{device} (not connected)</option>
            )}
          </select>
          <span className="muted">{channels !== null ? `${channels} channels` : ""}</span>
        </label>

        <table className="patch-table">
          <thead>
            <tr>
              <th>{implicit ? "The show's outputs" : "Device in the show"}</th>
              <th className="num">Needs</th>
              <th>Plays</th>
              <th>From channel</th>
              <th>On the interface</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => {
              const problem = problems.get(r.id);
              return (
                <tr key={r.id} className={r.play ? "" : "off"}>
                  <td>
                    {implicit ? (
                      <span className="muted">Outputs in order (the show names no devices)</span>
                    ) : (
                      <>
                        <strong>{r.id}</strong>
                        {r.name && (
                          <div className="muted small">
                            made for “{r.name}”{r.connected ? " · connected" : " · not connected here"}
                          </div>
                        )}
                      </>
                    )}
                  </td>
                  <td className="num" title={r.needs ? `The show routes it to channels ${r.lowest}–${r.lowest + r.needs - 1}` : undefined}>
                    {r.needs} ch
                  </td>
                  <td>
                    <input
                      type="checkbox"
                      checked={r.play}
                      onChange={(e) => set(r.id, { play: e.currentTarget.checked })}
                      aria-label={`Play ${r.id || "the show's outputs"}`}
                    />
                  </td>
                  <td>
                    <input
                      type="number"
                      min={1}
                      max={channels ?? 256}
                      value={r.first_channel}
                      disabled={!r.play}
                      onChange={(e) => set(r.id, { first_channel: Math.max(1, Math.floor(Number(e.currentTarget.value) || 1)) })}
                      aria-label={`First channel for ${r.id || "the show's outputs"}`}
                    />
                  </td>
                  <td className={problem ? "problem" : "muted"}>
                    {!r.play
                      ? "not played"
                      : r.needs === 0
                        ? "nothing routed"
                        : problem ?? `channels ${r.first_channel}–${r.first_channel + r.needs - 1}`}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {!implicit && (
          <p className="muted small">
            This version plays on one interface: each device the show names can play on it from any channel. Devices
            that don't play are silent.
          </p>
        )}
        <div className="dialog-buttons">
          <button onClick={onCancel}>Cancel</button>
          <button className="primary" onClick={apply}>
            Apply
          </button>
        </div>
      </section>
    </div>
  );
}
