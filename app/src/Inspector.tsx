// The inspector: the selected cue's fields, edited behind the Edit lock.
import { useEffect, useState } from "react";
import type { Continue, CueDetail, EditRequest, Level, Matrix, OutputDetail, Send } from "./api";

type Named = Send & { output: string };
/** Whether an edit was kept. */
type Kept = boolean | void | Promise<boolean>;

/** A level as typed: "" (none), "-inf" (silent), or dB. undefined: not a level. */
export function parseLevel(text: string): Level | null | undefined {
  const t = text.trim().toLowerCase().replace(/\s*db$/, "");
  if (t === "") return null;
  if (t === "-inf" || t === "-∞" || t === "off" || t === "silent") return "-inf";
  const n = Number(t);
  return Number.isFinite(n) ? n : undefined;
}

export function levelText(level: Level): string {
  return level === "-inf" ? "-inf" : String(Math.round(level * 100) / 100);
}

/** A duration as typed: seconds, or text the show file reads ("500ms", "1:23.5"); "" removes it. */
function durationValue(text: string): number | string | null {
  const t = text.trim();
  if (t === "") return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : t;
}

function secondsText(s: number): string {
  return s ? String(Math.round(s * 1000) / 1000) : "";
}

/** A text box that commits when it loses focus or on Enter (Ctrl+Enter in a multi-line one). */
function Field({
  value,
  onCommit,
  disabled,
  multiline,
  className,
  placeholder,
  title,
  label,
}: {
  value: string;
  /** false (or a promise of it): not kept, so the box shows the value again. */
  onCommit: (text: string) => Kept;
  disabled: boolean;
  multiline?: boolean;
  className?: string;
  placeholder?: string;
  title?: string;
  label: string;
}) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = () => {
    if (text === value) return;
    void Promise.resolve(onCommit(text)).then((kept) => {
      if (kept === false) setText(value);
    });
  };
  const common = {
    value: text,
    disabled,
    className,
    placeholder,
    title,
    "aria-label": label,
    onBlur: commit,
  };
  return multiline ? (
    <textarea
      {...common}
      rows={2}
      onChange={(e) => setText(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
          e.preventDefault();
          commit();
        }
      }}
    />
  ) : (
    <input
      {...common}
      type="text"
      onChange={(e) => setText(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          commit();
        }
      }}
    />
  );
}

export function Inspector({
  detail,
  locked,
  onUnlock,
  onEdit,
  onProblem,
  targetLabel,
}: {
  detail: CueDetail;
  locked: boolean;
  onUnlock: () => void;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
  targetLabel: (id: string) => string;
}) {
  const field = (path: string[], value: unknown) => onEdit({ kind: "field", cue: detail.id, path, value });
  const title = [detail.number, detail.name].filter(Boolean).join("  ") || `${detail.kind} cue`;
  return (
    <section className={locked ? "inspector locked" : "inspector"} aria-label="Inspector">
      <header className="inspector-head">
        <strong>{title}</strong>
        <span className="muted">{detail.kind}</span>
        {detail.target && <span className="muted">→ {targetLabel(detail.target)}</span>}
        <div className="spacer" />
        {locked ? (
          <button className="quiet" onClick={onUnlock} title="Allow editing cues (Edit → Unlock editing)">
            🔒 Locked: unlock to edit
          </button>
        ) : (
          <span className="editing-badge" title="Edits apply from each cue's next start">
            Editing
          </span>
        )}
      </header>

      <div className="inspector-body">
      <div className="inspector-grid">
        <label>
          <span>Number</span>
          <Field
            label="Number"
            value={detail.number}
            disabled={locked}
            className="short"
            onCommit={(t) => field(["number"], t.trim() === "" ? null : t.trim())}
          />
        </label>
        <label className="wide">
          <span>Name</span>
          <Field
            label="Name"
            value={detail.name}
            disabled={locked}
            onCommit={(t) => field(["name"], t.trim() === "" ? null : t)}
          />
        </label>
        <label>
          <span>Pre-wait</span>
          <Field
            label="Pre-wait"
            value={secondsText(detail.pre_wait)}
            disabled={locked}
            className="short"
            placeholder="0"
            title="Seconds, or 500ms, 1:23.5"
            onCommit={(t) => field(["pre_wait"], durationValue(t))}
          />
        </label>
        <label>
          <span>Post-wait</span>
          <Field
            label="Post-wait"
            value={secondsText(detail.post_wait)}
            disabled={locked}
            className="short"
            placeholder="0"
            title="Seconds, or 500ms, 1:23.5"
            onCommit={(t) => field(["post_wait"], durationValue(t))}
          />
        </label>
        <label>
          <span>Continue</span>
          <select
            value={detail.continue}
            disabled={locked}
            aria-label="Continue"
            onChange={(e) => {
              const v = e.target.value as Continue;
              field(["continue"], v === "none" ? null : v);
            }}
          >
            <option value="none">None</option>
            <option value="auto_continue">Auto-continue</option>
            <option value="auto_follow">Auto-follow</option>
          </select>
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={detail.armed}
            disabled={locked}
            onChange={(e) => field(["armed"], e.target.checked ? null : false)}
          />
          <span>Armed</span>
        </label>
        <label className="full">
          <span>Notes</span>
          <Field
            label="Notes"
            value={detail.notes}
            disabled={locked}
            multiline
            title="Ctrl+Enter or click away to keep"
            onCommit={(t) => field(["notes"], t.trim() === "" ? null : t)}
          />
        </label>
      </div>

      {detail.sound && (
        <Sound detail={detail} locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
      )}
      {detail.kind === "fade" && <p className="muted small">Fade fields (targets, duration, curve) come next.</p>}
      </div>
    </section>
  );
}

function Sound({
  detail,
  locked,
  onEdit,
  onProblem,
  field,
}: {
  detail: CueDetail;
  locked: boolean;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
  field: (path: string[], value: unknown) => Promise<boolean>;
}) {
  const sound = detail.sound!;
  const outputs = sound.outputs;
  // No sends written: it plays to the first output, at 0 dB, default matrix.
  const implicit = sound.sends.length === 0;
  const sends: Named[] =
    implicit && outputs.length > 0 ? [{ output: outputs[0].id, level: 0, matrix: null }] : sound.sends;
  const [open, setOpen] = useState<string | null>(null);
  useEffect(() => setOpen(null), [detail.id]);

  const setSends = (next: Named[]) => onEdit({ kind: "sends", cue: detail.id, sends: next });
  const change = (output: string, f: (s: Named) => Named) =>
    setSends(sends.map((s) => (s.output === output ? f(s) : s)));
  const toggle = (o: OutputDetail, on: boolean) =>
    on ? setSends([...sends, { output: o.id, level: 0, matrix: null }]) : setSends(sends.filter((s) => s.output !== o.id));

  return (
    <div className="inspector-sound">
      <div className="inspector-grid">
        <label>
          <span>Level</span>
          <Field
            label="Level"
            value={levelText(sound.level)}
            disabled={locked}
            className="short"
            title="dB (+24 at most), or -inf for silent"
            onCommit={(t) => {
              const l = parseLevel(t);
              if (l === undefined) {
                onProblem(`“${t}” isn't a level: dB, or -inf`);
                return false;
              }
              return field(["level"], l === 0 ? null : l);
            }}
          />
        </label>
        <span className="muted small">
          {sound.file_channels ? `${sound.file_channels}-channel file` : "file channels unknown"}
        </span>
      </div>

      <table className="sends">
        <thead>
          <tr>
            <th />
            <th>Output</th>
            <th>Send</th>
            <th>Matrix</th>
          </tr>
        </thead>
        <tbody>
          {outputs.map((o) => {
            const send = sends.find((s) => s.output === o.id);
            const last = !!send && sends.length === 1;
            return (
              <SendRow
                key={o.id}
                output={o}
                send={send}
                byDefault={implicit && !!send}
                locked={locked}
                last={last}
                open={open === o.id}
                fileChannels={sound.file_channels}
                onOpen={() => setOpen(open === o.id ? null : o.id)}
                onToggle={(on) => toggle(o, on)}
                onLevel={(level) => change(o.id, (s) => ({ ...s, level }))}
                onMatrix={(matrix) => change(o.id, (s) => ({ ...s, matrix }))}
                onProblem={onProblem}
              />
            );
          })}
        </tbody>
      </table>
      {!implicit && (
        <button
          className="quiet small"
          disabled={locked}
          onClick={() => setSends([])}
          title="Remove the sends: the cue plays to the show's first output"
        >
          Back to the default output
        </button>
      )}
    </div>
  );
}

function SendRow({
  output,
  send,
  byDefault,
  locked,
  last,
  open,
  fileChannels,
  onOpen,
  onToggle,
  onLevel,
  onMatrix,
  onProblem,
}: {
  output: OutputDetail;
  send: Named | undefined;
  byDefault: boolean;
  locked: boolean;
  last: boolean;
  open: boolean;
  fileChannels: number | null;
  onOpen: () => void;
  onToggle: (on: boolean) => void;
  onLevel: (level: Level) => Promise<boolean>;
  onMatrix: (matrix: Matrix | null) => Promise<boolean>;
  onProblem: (text: string) => void;
}) {
  const name = output.name && output.name !== output.id ? `${output.name} (${output.id})` : output.id;
  return (
    <>
      <tr className={send ? "" : "off"}>
        <td>
          <input
            type="checkbox"
            checked={!!send}
            disabled={locked || last}
            aria-label={`Send to ${output.id}`}
            title={last ? "A cue with no sends plays to the first output: to silence it, set the send to -inf" : undefined}
            onChange={(e) => onToggle(e.target.checked)}
          />
        </td>
        <td>
          {name}
          <span className="muted small"> · {output.channels.join(" ")}</span>
          {byDefault && <span className="muted small"> · by default</span>}
        </td>
        <td>
          {send && (
            <Field
              label={`Send level to ${output.id}`}
              value={levelText(send.level)}
              disabled={locked}
              className="short"
              title="dB, or -inf"
              onCommit={(t) => {
                const l = parseLevel(t);
                if (l === undefined) {
                  onProblem(`“${t}” isn't a level: dB, or -inf`);
                  return false;
                }
                return onLevel(l ?? 0);
              }}
            />
          )}
        </td>
        <td>
          {send && (
            <button className="quiet small" onClick={onOpen} aria-expanded={open}>
              {send.matrix ? "Custom" : "Default"} {open ? "▴" : "▾"}
            </button>
          )}
        </td>
      </tr>
      {send && open && (
        <tr className="matrix-row">
          <td />
          <td colSpan={3}>
            <MatrixGrid
              output={output}
              matrix={send.matrix}
              fileChannels={fileChannels}
              locked={locked}
              onMatrix={onMatrix}
              onProblem={onProblem}
            />
          </td>
        </tr>
      )}
    </>
  );
}

/** Rows: the output's channels; columns: the file's. A blank cell sends nothing. */
function MatrixGrid({
  output,
  matrix,
  fileChannels,
  locked,
  onMatrix,
  onProblem,
}: {
  output: OutputDetail;
  matrix: Matrix | null;
  fileChannels: number | null;
  locked: boolean;
  onMatrix: (matrix: Matrix | null) => Promise<boolean>;
  onProblem: (text: string) => void;
}) {
  const shown = matrix ?? output.default_matrix;
  const widest = Math.max(0, ...(shown ?? []).flatMap(([, ins]) => ins.map(([ch]) => ch)));
  const columns = Math.max(fileChannels ?? 0, widest, 1);
  const cell = (out: string, ch: number): Level | null =>
    shown?.find(([o]) => o === out)?.[1].find(([c]) => c === ch)?.[1] ?? null;
  const set = (out: string, ch: number, level: Level | null) => {
    const rows = output.channels.map((o): [string, [number, Level][]] => {
      const ins: [number, Level][] = [];
      for (let c = 1; c <= columns; c++) {
        const v = o === out && c === ch ? level : cell(o, c);
        if (v !== null) ins.push([c, v]);
      }
      return [o, ins];
    });
    return onMatrix(rows.filter(([, ins]) => ins.length > 0));
  };
  return (
    <div className="matrix">
      <table>
        <thead>
          <tr>
            <th className="muted small">out \ file</th>
            {Array.from({ length: columns }, (_, i) => (
              <th key={i}>{i + 1}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {output.channels.map((o) => (
            <tr key={o}>
              <th>{o}</th>
              {Array.from({ length: columns }, (_, i) => {
                const v = cell(o, i + 1);
                return (
                  <td key={i}>
                    <Field
                      label={`${output.id} ${o} from file channel ${i + 1}`}
                      value={v === null ? "" : levelText(v)}
                      disabled={locked || !matrix}
                      className="cell"
                      placeholder="—"
                      onCommit={(t) => {
                        const l = parseLevel(t);
                        if (l === undefined) {
                          onProblem(`“${t}” isn't a level: dB, -inf, or blank`);
                          return false;
                        }
                        return set(o, i + 1, l);
                      }}
                    />
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
      <div className="matrix-buttons">
        {matrix ? (
          <button className="quiet small" disabled={locked} onClick={() => onMatrix(null)}>
            Use the default matrix
          </button>
        ) : (
          <button
            className="quiet small"
            disabled={locked}
            onClick={() =>
              onMatrix(output.default_matrix ?? output.channels.map((o, i): [string, [number, Level][]] => [o, [[Math.min(i + 1, columns), 0]]]))
            }
          >
            Customize
          </button>
        )}
        {!matrix && <span className="muted small">The default: {output.default_matrix ? "shown above" : "the file's channels in order"}.</span>}
      </div>
    </div>
  );
}
