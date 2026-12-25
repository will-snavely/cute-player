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
  targets,
}: {
  detail: CueDetail;
  locked: boolean;
  onUnlock: () => void;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
  targetLabel: (id: string) => string;
  /** Cues a fade can act on: id and label, in show order. */
  targets: { id: string; label: string }[];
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
      {detail.fade && (
        <Fade
          detail={detail}
          locked={locked}
          targets={targets}
          onEdit={onEdit}
          onProblem={onProblem}
          field={field}
        />
      )}
      {detail.code !== null && (
        <div className="inspector-script">
          <div className="inspector-subhead">Script (Luau)</div>
          <pre className="script-code" aria-label="Script">
            {detail.code || "(empty)"}
          </pre>
          <div className="muted">Read-only here: edit scripts in cute's editor.</div>
        </div>
      )}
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
      <SendsTable
        cue={detail.id}
        written={sound.sends}
        outputs={sound.outputs}
        fileChannels={sound.file_channels}
        locked={locked}
        fading={false}
        onEdit={onEdit}
        onProblem={onProblem}
      />
    </div>
  );
}

/** A number as typed; "" is null (not set); undefined: not a number. */
function parseNumber(text: string): number | null | undefined {
  const t = text.trim();
  if (t === "") return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : undefined;
}

/** "x, y" (or one number, when `one` allows it) as typed; "" is null. */
function parsePair(text: string, one: boolean): { x: number; y: number } | number | null | undefined {
  const t = text.trim();
  if (t === "") return null;
  const parts = t.split(/[\s,]+/).filter(Boolean).map(Number);
  if (parts.some((n) => !Number.isFinite(n))) return undefined;
  if (parts.length === 1 && one) return parts[0];
  if (parts.length === 2) return { x: parts[0], y: parts[1] };
  return undefined;
}

function pairText(p: [number, number] | null): string {
  if (!p) return "";
  return p[0] === p[1] ? String(p[0]) : `${p[0]}, ${p[1]}`;
}

/** A fade's fields: its target, how it moves, and what it moves the target to. */
function Fade({
  detail,
  locked,
  targets,
  onEdit,
  onProblem,
  field,
}: {
  detail: CueDetail;
  locked: boolean;
  targets: { id: string; label: string }[];
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
  field: (path: string[], value: unknown) => Promise<boolean>;
}) {
  const fade = detail.fade!;
  const choices = targets.filter((t) => t.id !== detail.id);
  const known = choices.some((t) => t.id === detail.target);
  /** A field holding a number, or nothing ("" removes it: not faded). */
  const numberField = (label: string, key: string, value: number | null, title: string, extra = "") => (
    <label>
      <span>{label}</span>
      <Field
        label={label}
        value={value === null ? "" : String(value)}
        disabled={locked}
        className="short"
        placeholder="—"
        title={title}
        onCommit={(t) => {
          const n = parseNumber(t);
          if (n === undefined) {
            onProblem(`“${t}” isn't a number${extra}`);
            return false;
          }
          return field([key], n);
        }}
      />
    </label>
  );
  const showSound = fade.target_sound || fade.level !== null || fade.sends.length > 0 || fade.rate !== null;
  const showPicture =
    fade.target_picture ||
    fade.opacity !== null ||
    fade.position !== null ||
    fade.scale !== null ||
    fade.rotation !== null;
  return (
    <div className="inspector-fade">
      <div className="inspector-grid">
        <label className="wide">
          <span>Target</span>
          <select
            value={detail.target ?? ""}
            disabled={locked}
            aria-label="Target"
            onChange={(e) => void field(["target"], e.target.value)}
          >
            {!known && <option value={detail.target ?? ""}>{detail.target ?? "(none)"} (not in the show)</option>}
            {choices.map((t) => (
              <option key={t.id} value={t.id}>
                {t.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          <span>Duration</span>
          <Field
            label="Duration"
            value={String(Math.round(fade.duration * 1000) / 1000)}
            disabled={locked}
            className="short"
            title="Seconds, or 500ms, 1:23.5 (blank: 5 s)"
            onCommit={(t) => field(["duration"], durationValue(t))}
          />
        </label>
        <label>
          <span>Curve</span>
          <select
            value={fade.curve}
            disabled={locked}
            aria-label="Curve"
            onChange={(e) => void field(["curve"], e.target.value === "s_curve" ? null : e.target.value)}
          >
            <option value="s_curve">S-curve</option>
            <option value="linear">Linear</option>
          </select>
        </label>
        <label>
          <span>Mode</span>
          <select
            value={fade.relative ? "relative" : "absolute"}
            disabled={locked}
            aria-label="Mode"
            title="Absolute: to these values. Relative: by them (levels added, scale multiplied)."
            onChange={(e) => void field(["mode"], e.target.value === "relative" ? "relative" : null)}
          >
            <option value="absolute">To (absolute)</option>
            <option value="relative">By (relative)</option>
          </select>
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={fade.stop_target_when_done}
            disabled={locked}
            aria-label="Stop the target when done"
            onChange={(e) => void field(["stop_target_when_done"], e.target.checked ? true : null)}
          />
          <span>Stop the target when done</span>
        </label>
      </div>

      {showSound && (
        <>
          <div className="inspector-grid fade-targets">
            <label>
              <span>Level</span>
              <Field
                label="Fade level"
                value={fade.level === null ? "" : levelText(fade.level)}
                disabled={locked}
                className="short"
                placeholder="—"
                title="dB, or -inf to fade out; blank: the level isn't faded"
                onCommit={(t) => {
                  const l = parseLevel(t);
                  if (l === undefined) {
                    onProblem(`“${t}” isn't a level: dB, -inf, or blank`);
                    return false;
                  }
                  return field(["level"], l);
                }}
              />
            </label>
            {numberField("Rate", "rate", fade.rate, "Playback speed, 1 is normal; blank: not faded", " (1 is normal speed)")}
            <span className="muted small">Blank: not faded.</span>
          </div>
          <SendsTable
            cue={detail.id}
            written={fade.sends}
            outputs={fade.outputs}
            fileChannels={fade.file_channels}
            locked={locked}
            fading
            onEdit={onEdit}
            onProblem={onProblem}
          />
        </>
      )}

      {showPicture && (
        <div className="inspector-grid fade-targets">
          {numberField("Opacity", "opacity", fade.opacity, "0-100; blank: not faded")}
          {numberField("Rotation", "rotation", fade.rotation, "Degrees clockwise; blank: not faded")}
          <label>
            <span>Position</span>
            <Field
              label="Position"
              value={pairText(fade.position)}
              disabled={locked}
              className="short"
              placeholder="—"
              title="x, y in pixels from the stage's center; blank: not faded"
              onCommit={(t) => {
                const p = parsePair(t, false);
                if (p === undefined) {
                  onProblem(`“${t}” isn't a position: x, y`);
                  return false;
                }
                return field(["position"], p);
              }}
            />
          </label>
          <label>
            <span>Scale</span>
            <Field
              label="Scale"
              value={pairText(fade.scale)}
              disabled={locked}
              className="short"
              placeholder="—"
              title="One number, or x, y (1 is its size); blank: not faded"
              onCommit={(t) => {
                const s = parsePair(t, true);
                if (s === undefined) {
                  onProblem(`“${t}” isn't a scale: a number, or x, y`);
                  return false;
                }
                return field(["scale"], s);
              }}
            />
          </label>
        </div>
      )}
      {!showSound && !showPicture && <p className="muted small">Its target has nothing to fade.</p>}
    </div>
  );
}

/**
 * A cue's sends: which outputs, each level, each matrix. For a sound cue,
 * none written means the first output; for a fade, the sends it moves (none:
 * it moves no send).
 */
function SendsTable({
  cue,
  written,
  outputs,
  fileChannels,
  locked,
  fading,
  onEdit,
  onProblem,
}: {
  cue: string;
  written: Named[];
  outputs: OutputDetail[];
  fileChannels: number | null;
  locked: boolean;
  fading: boolean;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
}) {
  // A sound cue with no sends written plays to the first output, at 0 dB, default matrix.
  const implicit = !fading && written.length === 0;
  const sends: Named[] =
    implicit && outputs.length > 0 ? [{ output: outputs[0].id, level: 0, matrix: null }] : written;
  const [open, setOpen] = useState<string | null>(null);
  useEffect(() => setOpen(null), [cue]);

  const setSends = (next: Named[]) => onEdit({ kind: "sends", cue, sends: next });
  const change = (output: string, f: (s: Named) => Named) =>
    setSends(sends.map((s) => (s.output === output ? f(s) : s)));
  const toggle = (o: OutputDetail, on: boolean) =>
    on ? setSends([...sends, { output: o.id, level: 0, matrix: null }]) : setSends(sends.filter((s) => s.output !== o.id));

  return (
    <>
      <table className="sends">
        <thead>
          <tr>
            <th />
            <th>{fading ? "Fades the send to" : "Output"}</th>
            <th>{fading ? "Level" : "Send"}</th>
            <th>Matrix</th>
          </tr>
        </thead>
        <tbody>
          {outputs.map((o) => {
            const send = sends.find((s) => s.output === o.id);
            const last = !fading && !!send && sends.length === 1;
            return (
              <SendRow
                key={o.id}
                output={o}
                send={send}
                byDefault={implicit && !!send}
                locked={locked}
                last={last}
                fading={fading}
                open={open === o.id}
                fileChannels={fileChannels}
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
      {!implicit && !fading && (
        <button
          className="quiet small"
          disabled={locked}
          onClick={() => setSends([])}
          title="Remove the sends: the cue plays to the show's first output"
        >
          Back to the default output
        </button>
      )}
    </>
  );
}

function SendRow({
  output,
  send,
  byDefault,
  locked,
  last,
  fading,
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
  fading: boolean;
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
            aria-label={fading ? `Fade the send to ${output.id}` : `Send to ${output.id}`}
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
              {fading ? (send.matrix ? "Fades" : "Left as it is") : send.matrix ? "Custom" : "Default"}{" "}
              {open ? "▴" : "▾"}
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
              fading={fading}
              onMatrix={onMatrix}
              onProblem={onProblem}
            />
          </td>
        </tr>
      )}
    </>
  );
}

/** Rows: the output's channels; columns: the file's. A blank cell sends
 *  nothing (in a fade: that crosspoint isn't faded). */
function MatrixGrid({
  output,
  matrix,
  fileChannels,
  locked,
  fading,
  onMatrix,
  onProblem,
}: {
  output: OutputDetail;
  matrix: Matrix | null;
  fileChannels: number | null;
  locked: boolean;
  fading: boolean;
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
            {fading ? "Leave the matrix as it is" : "Use the default matrix"}
          </button>
        ) : (
          <button
            className="quiet small"
            disabled={locked}
            onClick={() =>
              onMatrix(output.default_matrix ?? output.channels.map((o, i): [string, [number, Level][]] => [o, [[Math.min(i + 1, columns), 0]]]))
            }
          >
            {fading ? "Fade the matrix too" : "Customize"}
          </button>
        )}
        {fading ? (
          <span className="muted small">
            {matrix
              ? "Each crosspoint fades to its level; a blank one is left as it is."
              : "The fade leaves the matrix as it is (the grid shows the default, to start from)."}
          </span>
        ) : (
          !matrix && (
            <span className="muted small">
              The default: {output.default_matrix ? "shown above" : "the file's channels in order"}.
            </span>
          )
        )}
      </div>
    </div>
  );
}
