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
  type DisplaySetup,
  type EditView,
  type OutputSetup,
  type PartName,
  type SetupDetail,
  type SetupRequest,
  type ShowView,
  type StageSetup,
} from "./api";
import { Field } from "./Inspector";

type Tab = "general" | "outputs" | "devices" | "stages" | "displays";

/** The outputs, devices, stages or displays of a setup. */
function itemsOf(d: SetupDetail, part: PartName): { id: string }[] {
  return part === "output" ? d.outputs : part === "device" ? d.devices : part === "stage" ? d.stages : d.displays;
}

const NOUNS: Record<PartName, string> = {
  output: "audio output",
  device: "audio device",
  stage: "stage",
  display: "display",
};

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
  const [picked, setPicked] = useState<Record<PartName, string | null>>({
    output: null,
    device: null,
    stage: null,
    display: null,
  });
  const pick = (part: PartName, id: string | null) => setPicked((p) => ({ ...p, [part]: id }));
  const [problem, setProblem] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const d = await player.setupDetail();
      setDetail(d);
      // Keep each pick while it's there, else the first.
      setPicked((p) => {
        const keep = (part: PartName) => {
          const ids = itemsOf(d, part).map((x) => x.id);
          const now = p[part];
          return now && ids.includes(now) ? now : ids[0] ?? null;
        };
        return { output: keep("output"), device: keep("device"), stage: keep("stage"), display: keep("display") };
      });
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
    const id = freeId(part, itemsOf(detail, part).map((x) => x.id));
    const firstStage = detail.stages[0]?.id;
    const item =
      part === "output"
        ? { id, channels: 2 }
        : part === "stage"
          ? { id, width: 1920, height: 1080 }
          : part === "display"
            ? { id, stage: firstStage }
            : { id };
    if (await change({ kind: "add", part, item })) pick(part, id);
  };

  const rename = async (part: PartName, id: string, text: string) => {
    const to = text.trim();
    const made = await change({ kind: "field", part, id, path: ["id"], value: to });
    if (made) pick(part, to);
    return made;
  };

  const disabled = locked || !detail;
  const note = locked
    ? "Unlock editing (Edit menu) to change the show's setup."
    : running
      ? "Stop the show to change its outputs, devices, stages, displays or media folder (that reopens it). The title can change now."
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
              ["stages", "Stages"],
              ["displays", "Displays"],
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
            selected={picked.output}
            onSelect={(id) => pick("output", id)}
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
            selected={picked.device}
            onSelect={(id) => pick("device", id)}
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

        {detail && tab === "stages" && (
          <PartPane
            part="stage"
            items={detail.stages}
            selected={picked.stage}
            onSelect={(id) => pick("stage", id)}
            disabled={disabled}
            onAdd={() => void add("stage")}
            change={change}
            describe={(s) => `${s.width} × ${s.height}${s.name ? ` · ${s.name}` : ""}`}
            empty="The show has no stages: video and image cues need one to play on."
          >
            {(s) => <StageForm stage={s} disabled={disabled} change={change} rename={(t) => rename("stage", s.id, t)} />}
          </PartPane>
        )}

        {detail && tab === "displays" && (
          <PartPane
            part="display"
            items={detail.displays}
            selected={picked.display}
            onSelect={(id) => pick("display", id)}
            disabled={disabled || detail.stages.length === 0}
            onAdd={() => void add("display")}
            change={change}
            describe={(d) => `${d.stage}${d.name ? ` · ${d.name}` : ""}`}
            empty={
              detail.stages.length === 0
                ? "Add a stage first: a display shows one."
                : "The show has no displays: its first stage shows in a preview window."
            }
          >
            {(d) => (
              <DisplayForm
                display={d}
                stages={detail.stages}
                disabled={disabled}
                change={change}
                rename={(t) => rename("display", d.id, t)}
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
  const noun = NOUNS[part];
  return (
    <div className="setup-pane">
      <div className="setup-list">
        <ul role="listbox" aria-label={`${noun}s`}>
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
          <button disabled={disabled} onClick={onAdd} title={`Add ${/^[aeiou]/.test(noun) ? "an" : "a"} ${noun}`}>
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

/** A whole number of pixels, at least `min`; undefined: not one. */
function parsePixels(text: string, min: number): number | undefined {
  const t = text.trim();
  return /^\d+$/.test(t) && Number(t) >= min ? Number(t) : undefined;
}

function StageForm({
  stage,
  disabled,
  change,
  rename,
}: {
  stage: StageSetup;
  disabled: boolean;
  change: (edit: SetupRequest) => Promise<boolean>;
  rename: (text: string) => Promise<boolean>;
}) {
  const field = (path: string[], value: unknown) =>
    change({ kind: "field", part: "stage", id: stage.id, path, value });
  const size = (key: "width" | "height", t: string) => {
    const n = parsePixels(t, 1);
    return n === undefined ? false : field([key], n);
  };
  return (
    <>
      <label>
        <span>Id</span>
        <Field
          label="Stage id"
          value={stage.id}
          disabled={disabled}
          title="Cues and displays name it by this id; renaming it changes them too"
          onCommit={rename}
        />
      </label>
      <label>
        <span>Name</span>
        <Field label="Stage name" value={stage.name} disabled={disabled} onCommit={(t) => field(["name"], t.trim() || null)} />
      </label>
      <label>
        <span>Width</span>
        <Field label="Stage width" value={String(stage.width)} disabled={disabled} onCommit={(t) => size("width", t)} />
      </label>
      <label>
        <span>Height</span>
        <Field label="Stage height" value={String(stage.height)} disabled={disabled} onCommit={(t) => size("height", t)} />
      </label>
      <p className="muted small">
        A stage is a canvas in pixels that cues are placed on; displays show it, or part of it.{" "}
        {stage.users.length > 0 ? `On it: ${stage.users.join(", ")}.` : "No cue or display names it."} A video or image
        cue that names no stage plays on the first.
      </p>
    </>
  );
}

function DisplayForm({
  display,
  stages,
  disabled,
  change,
  rename,
}: {
  display: DisplaySetup;
  stages: StageSetup[];
  disabled: boolean;
  change: (edit: SetupRequest) => Promise<boolean>;
  rename: (text: string) => Promise<boolean>;
}) {
  const field = (path: string[], value: unknown) =>
    change({ kind: "field", part: "display", id: display.id, path, value });
  const stage = stages.find((s) => s.id === display.stage);
  const region = display.region;
  const setRegion = (r: [number, number, number, number] | null) =>
    field(["region"], r && { x: r[0], y: r[1], width: r[2], height: r[3] });
  const regionField = (i: number, label: string) => (
    <label>
      <span>{label}</span>
      <Field
        label={`Region ${label.toLowerCase()}`}
        value={region ? String(region[i]) : ""}
        disabled={disabled || !region}
        onCommit={(t) => {
          const n = parsePixels(t, i < 2 ? 0 : 1);
          if (n === undefined || !region) return false;
          const r = [...region] as [number, number, number, number];
          r[i] = n;
          return setRegion(r);
        }}
      />
    </label>
  );
  return (
    <>
      <label>
        <span>Id</span>
        <Field
          label="Display id"
          value={display.id}
          disabled={disabled}
          title="This computer's display patch follows a rename"
          onCommit={rename}
        />
      </label>
      <label>
        <span>Monitor</span>
        <Field
          label="Monitor name"
          value={display.name}
          disabled={disabled}
          placeholder="the monitor it was made for"
          title="Matched against connected monitors when the show opens"
          onCommit={(t) => field(["name"], t.trim() || null)}
        />
      </label>
      <label>
        <span>Stage</span>
        <select
          aria-label="Display stage"
          className="setup-select"
          value={display.stage}
          disabled={disabled}
          onChange={(e) => void field(["stage"], e.currentTarget.value)}
        >
          {!stage && <option value={display.stage}>{display.stage} (not in the show)</option>}
          {stages.map((s) => (
            <option key={s.id} value={s.id}>
              {s.id} · {s.width} × {s.height}
            </option>
          ))}
        </select>
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={region !== null}
          disabled={disabled || !stage}
          onChange={(e) => void setRegion(e.currentTarget.checked && stage ? [0, 0, stage.width, stage.height] : null)}
        />
        <span>Shows part of the stage</span>
      </label>
      {region && (
        <>
          {regionField(0, "X")}
          {regionField(1, "Y")}
          {regionField(2, "Width")}
          {regionField(3, "Height")}
        </>
      )}
      <p className="muted small">
        {region
          ? `Shows ${region[2]} × ${region[3]} of the stage from (${region[0]}, ${region[1]}), its top-left corner.`
          : "Shows the whole stage."}{" "}
        Where it shows on this computer is the Video menu's display patch.
      </p>
    </>
  );
}