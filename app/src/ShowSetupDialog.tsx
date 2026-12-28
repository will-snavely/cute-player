// Show Setup: the show's own settings, edited in its file. Its title and
// media folder; its audio outputs (what cues send to) and audio devices (the
// interfaces it was made for, and which of their channels each output's
// channels land on). Behind the Edit lock; a change to the outputs, devices
// or media folder reopens the show, so it needs nothing running.
import { useCallback, useEffect, useState, type ReactNode } from "react";
import {
  errorText,
  player,
  type DeviceSetup,
  type EditView,
  type OutputSetup,
  type PartName,
  type SetupDetail,
  type SetupRequest,
  type ShowView,
} from "./api";
import { Field } from "./Inspector";

type Tab = "general" | "outputs" | "devices";

/** An id like `base` that none of `taken` is: base, base2, base3... */
function freeId(base: string, taken: string[]): string {
  if (!taken.includes(base)) return base;
  for (let n = 2; ; n++) if (!taken.includes(`${base}${n}`)) return `${base}${n}`;
}

/** "2" is a count of channels; "L, R" names them. undefined: not readable. */
function parseChannels(text: string): number | string[] | undefined {
  const t = text.trim();
  if (/^\d+$/.test(t)) return Number(t) >= 1 ? Number(t) : undefined;
  const names = t
    .split(",")
    .map((s) => s.trim())
    .filter((s) => s !== "");
  return names.length > 0 && new Set(names).size === names.length ? names : undefined;
}

/** "1, 2" -> [1, 2]; undefined: not channel numbers. */
function parseDests(text: string): number[] | undefined {
  const parts = text
    .split(/[,\s]+/)
    .map((s) => s.trim())
    .filter((s) => s !== "");
  const nums = parts.map(Number);
  return parts.length > 0 && nums.every((n) => Number.isInteger(n) && n >= 1) ? nums : undefined;
}

/** Routes as cute writes them: one device channel as a number, more as a list. */
function routesValue(routes: [string, number[]][]): Record<string, number | number[]> | null {
  if (routes.length === 0) return null;
  return Object.fromEntries(routes.map(([k, d]) => [k, d.length === 1 ? d[0] : d]));
}

export function ShowSetupDialog({
  show,
  locked,
  running,
  onEdited,
  onClose,
}: {
  /** The open show: read again when it changes (an undo, say). */
  show: ShowView;
  locked: boolean;
  running: boolean;
  onEdited: (view: EditView) => void;
  onClose: () => void;
}) {
  const [detail, setDetail] = useState<SetupDetail | null>(null);
  const [tab, setTab] = useState<Tab>("general");
  const [output, setOutput] = useState<string | null>(null);
  const [device, setDevice] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const d = await player.setupDetail();
      setDetail(d);
      setOutput((o) => (o && d.outputs.some((x) => x.id === o) ? o : d.outputs[0]?.id ?? null));
      setDevice((v) => (v && d.devices.some((x) => x.id === v) ? v : d.devices[0]?.id ?? null));
    } catch (e) {
      setProblem(errorText(e));
    }
  }, []);
  useEffect(() => void reload(), [reload, show]);

  /** Make a change; whether it was made (a refusal is shown here). */
  const change = useCallback(
    async (edit: SetupRequest): Promise<boolean> => {
      try {
        onEdited(await player.editSetup(edit));
        setProblem(null);
        return true;
      } catch (e) {
        setProblem(errorText(e));
        return false;
      } finally {
        await reload();
      }
    },
    [onEdited, reload],
  );

  const add = async (part: PartName) => {
    if (!detail) return;
    const list = part === "output" ? detail.outputs : detail.devices;
    const id = freeId(part, list.map((x) => x.id));
    const item = part === "output" ? { id, channels: 2 } : { id };
    if (await change({ kind: "add", part, item })) {
      if (part === "output") setOutput(id);
      else setDevice(id);
    }
  };

  const rename = async (part: PartName, id: string, text: string) => {
    const to = text.trim();
    const made = await change({ kind: "field", part, id, path: ["id"], value: to });
    if (made) {
      if (part === "output") setOutput(to);
      else setDevice(to);
    }
    return made;
  };

  const disabled = locked || !detail;
  const note = locked
    ? "Unlock editing (Edit menu) to change the show's setup."
    : running
      ? "Stop the show to change its outputs, devices or media folder (that reopens it). The title can change now."
      : "Changes are made to the show as you go, like any edit: undo them with Ctrl+Z, keep them with Save.";

  return (
    <div className="overlay">
      <section className="dialog setup" role="dialog" aria-labelledby="setup-title">
        <h2 id="setup-title">Show setup</h2>
        <p className="muted small">{note}</p>
        <div className="tabs setup-tabs" role="tablist">
          {(
            [
              ["general", "General"],
              ["outputs", "Audio outputs"],
              ["devices", "Audio devices"],
            ] as [Tab, string][]
          ).map(([id, text]) => (
            <button
              key={id}
              role="tab"
              aria-selected={tab === id}
              className={`tab ${tab === id ? "active" : ""}`}
              onClick={() => setTab(id)}
            >
              {text}
            </button>
          ))}
        </div>

        {detail && tab === "general" && (
          <div className="setup-form">
            <label>
              <span>Title</span>
              <Field
                label="Title"
                value={detail.title}
                disabled={disabled}
                onCommit={(t) => change({ kind: "setting", name: "title", value: t.trim() || null })}
              />
            </label>
            <label>
              <span>Media folder</span>
              <Field
                label="Media folder"
                value={detail.media_dir ?? ""}
                placeholder="media"
                title="The folder the show's media paths start with"
                disabled={disabled}
                onCommit={(t) => change({ kind: "setting", name: "media_dir", value: t.trim() || null })}
              />
            </label>
            <p className="muted small">
              Cues name their files from the show file's folder (media/door.wav). The media folder is the part of those
              paths that a folder chosen in the Media menu stands for, on a computer where the media is elsewhere.
            </p>
          </div>
        )}

        {detail && tab === "outputs" && (
          <PartPane
            part="output"
            items={detail.outputs}
            selected={output}
            onSelect={setOutput}
            disabled={disabled}
            onAdd={() => void add("output")}
            change={change}
            describe={(o) => `${o.channels.length} ch`}
            empty="The show has no audio outputs: its sounds play to the device's channels in order."
          >
            {(o) => (
              <OutputForm output={o} disabled={disabled} change={change} rename={(t) => rename("output", o.id, t)} />
            )}
          </PartPane>
        )}

        {detail && tab === "devices" && (
          <PartPane
            part="device"
            items={detail.devices}
            selected={device}
            onSelect={setDevice}
            disabled={disabled}
            onAdd={() => void add("device")}
            change={change}
            describe={(d) => d.name || "no interface named"}
            empty="The show names no audio devices: its outputs play on the main interface, their channels in order."
          >
            {(d) => (
              <DeviceForm
                device={d}
                outputs={detail.outputs}
                disabled={disabled}
                change={change}
                rename={(t) => rename("device", d.id, t)}
              />
            )}
          </PartPane>
        )}

        {problem && (
          <p className="problem small" role="alert">
            {problem}
          </p>
        )}
        <div className="dialog-buttons">
          <button className="primary" onClick={onClose}>
            Done
          </button>
        </div>
      </section>
    </div>
  );
}

/** A list of outputs or devices (add, move, delete), and the selected one's form. */
function PartPane<T extends { id: string }>({
  part,
  items,
  selected,
  onSelect,
  disabled,
  onAdd,
  change,
  describe,
  empty,
  children,
}: {
  part: PartName;
  items: T[];
  selected: string | null;
  onSelect: (id: string) => void;
  disabled: boolean;
  onAdd: () => void;
  change: (edit: SetupRequest) => Promise<boolean>;
  describe: (item: T) => string;
  empty: string;
  children: (item: T) => ReactNode;
}) {
  const index = items.findIndex((x) => x.id === selected);
  const current = index >= 0 ? items[index] : null;
  const noun = part === "output" ? "output" : "device";
  return (
    <div className="setup-pane">
      <div className="setup-list">
        <ul role="listbox" aria-label={`Audio ${noun}s`}>
          {items.map((x, i) => (
            <li
              key={x.id}
              role="option"
              aria-selected={x.id === selected}
              className={x.id === selected ? "selected" : ""}
              onClick={() => onSelect(x.id)}
            >
              <strong>{x.id}</strong>
              <span className="muted small">
                {describe(x)}
                {i === 0 && items.length > 1 ? " · first" : ""}
              </span>
            </li>
          ))}
          {items.length === 0 && <li className="muted small">{empty}</li>}
        </ul>
        <div className="setup-list-buttons">
          <button disabled={disabled} onClick={onAdd} title={`Add an audio ${noun}`}>
            Add
          </button>
          <button
            disabled={disabled || index <= 0}
            onClick={() => current && void change({ kind: "move", part, id: current.id, up: true })}
            aria-label="Move up"
          >
            ↑
          </button>
          <button
            disabled={disabled || index < 0 || index >= items.length - 1}
            onClick={() => current && void change({ kind: "move", part, id: current.id, up: false })}
            aria-label="Move down"
          >
            ↓
          </button>
          <button
            disabled={disabled || !current}
            onClick={() => current && void change({ kind: "delete", part, id: current.id })}
          >
            Delete
          </button>
        </div>
      </div>
      <div className="setup-form">{current ? children(current) : null}</div>
    </div>
  );
}

function OutputForm({
  output,
  disabled,
  change,
  rename,
}: {
  output: OutputSetup;
  disabled: boolean;
  change: (edit: SetupRequest) => Promise<boolean>;
  rename: (text: string) => Promise<boolean>;
}) {
  const field = (path: string[], value: unknown) =>
    change({ kind: "field", part: "output", id: output.id, path, value });
  return (
    <>
      <label>
        <span>Id</span>
        <Field
          label="Output id"
          value={output.id}
          disabled={disabled}
          title="Cues send to it by this id; renaming it changes them too"
          onCommit={rename}
        />
      </label>
      <label>
        <span>Name</span>
        <Field
          label="Output name"
          value={output.name}
          disabled={disabled}
          onCommit={(t) => field(["name"], t.trim() || null)}
        />
      </label>
      <label>
        <span>Channels</span>
        <Field
          label="Output channels"
          value={output.named ? output.channels.join(", ") : String(output.channels.length)}
          disabled={disabled}
          title="How many (2), or their names (L, R)"
          onCommit={(t) => {
            const value = parseChannels(t);
            return value === undefined ? false : field(["channels"], value);
          }}
        />
      </label>
      <p className="muted small">
        {output.senders.length > 0
          ? `Sent to by ${output.senders.join(", ")}.`
          : "No cue sends to it by name."}{" "}
        A cue that names no outputs plays to the first.
      </p>
    </>
  );
}

function DeviceForm({
  device,
  outputs,
  disabled,
  change,
  rename,
}: {
  device: DeviceSetup;
  outputs: OutputSetup[];
  disabled: boolean;
  change: (edit: SetupRequest) => Promise<boolean>;
  rename: (text: string) => Promise<boolean>;
}) {
  const field = (path: string[], value: unknown) =>
    change({ kind: "field", part: "device", id: device.id, path, value });
  const setRoutes = (routes: [string, number[]][]) => field(["routes"], routesValue(routes));
  // What a route can name: an output (its channels in order), or one of its channels.
  const references = outputs.flatMap((o) => [
    o.id,
    ...(o.channels.length > 1 ? o.channels.map((c) => `${o.id}.${c}`) : []),
  ]);
  const unrouted = references.find((r) => !device.routes.some(([k]) => k === r));
  return (
    <>
      <label>
        <span>Id</span>
        <Field
          label="Device id"
          value={device.id}
          disabled={disabled}
          title="This computer's device patch follows a rename"
          onCommit={rename}
        />
      </label>
      <label>
        <span>Interface</span>
        <Field
          label="Interface name"
          value={device.name}
          disabled={disabled}
          placeholder="the interface it was made for"
          title="Matched against connected interfaces when the show opens"
          onCommit={(t) => field(["name"], t.trim() || null)}
        />
      </label>
      <table className="patch-table routes">
        <thead>
          <tr>
            <th>Output</th>
            <th>Device channels</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {device.routes.map(([key, dests], i) => (
            <tr key={key}>
              <td>
                <select
                  value={key}
                  disabled={disabled}
                  aria-label="Routed output"
                  onChange={(e) =>
                    void setRoutes(device.routes.map((r, j) => (j === i ? [e.currentTarget.value, r[1]] : r)))
                  }
                >
                  {!references.includes(key) && <option value={key}>{key} (not in the show)</option>}
                  {references.map((r) => (
                    <option key={r} value={r} disabled={r !== key && device.routes.some(([k]) => k === r)}>
                      {r}
                    </option>
                  ))}
                </select>
              </td>
              <td>
                <Field
                  label={`Device channels for ${key}`}
                  value={dests.join(", ")}
                  disabled={disabled}
                  title="Device channels, from 1: an output's channels land on them in order"
                  onCommit={(t) => {
                    const d = parseDests(t);
                    return d === undefined
                      ? false
                      : setRoutes(device.routes.map((r, j) => (j === i ? [r[0], d] : r)));
                  }}
                />
              </td>
              <td>
                <button
                  disabled={disabled}
                  aria-label={`Remove the route for ${key}`}
                  onClick={() => void setRoutes(device.routes.filter((_, j) => j !== i))}
                >
                  ×
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <div>
        <button
          disabled={disabled || unrouted === undefined}
          onClick={() => {
            if (unrouted === undefined) return;
            const used = device.routes.flatMap(([, d]) => d);
            const next = used.length > 0 ? Math.max(...used) + 1 : 1;
            const width = outputs.find((o) => o.id === unrouted)?.channels.length ?? 1;
            void setRoutes([...device.routes, [unrouted, Array.from({ length: width }, (_, k) => next + k)]]);
          }}
        >
          Add route
        </button>
      </div>
      <p className="muted small">
        An output's channels land on the device channels listed, in order; one channel (mains.L) lands on each listed.
        Where the device plays on this computer is the Audio menu's device patch.
      </p>
    </>
  );
}
