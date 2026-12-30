// The inspector: the selected cue's fields, edited behind the Edit lock.
import { useEffect, useState, type ReactNode } from "react";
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
export function Field({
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

type TabId = "basics" | "fade" | "time" | "levels" | "geometry" | "script";

/** The inspector's tabs for a cue, in QLab's order: only those it has. */
export function tabsFor(d: CueDetail): [TabId, string][] {
  const fade = d.fade ? fadeShows(d.fade) : null;
  const tabs: [TabId, string][] = [["basics", "Basics"]];
  if (d.fade) tabs.push(["fade", "Fade"]);
  if (d.media) tabs.push(["time", d.playback ? "Time & Loops" : "Time"]);
  if (d.sound || fade?.sound) tabs.push(["levels", "Audio Levels"]);
  if (d.picture || fade?.picture) tabs.push(["geometry", "Geometry"]);
  if (d.code !== null) tabs.push(["script", "Script"]);
  return tabs;
}

export function Inspector({
  detail,
  locked,
  onUnlock,
  onEdit,
  onChangeFile,
  onProblem,
  targetLabel,
  targets,
  headerEnd,
}: {
  detail: CueDetail;
  locked: boolean;
  onUnlock: () => void;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  /** Choose another file for a media cue; none while it can't be (the show runs). */
  onChangeFile?: () => void;
  onProblem: (text: string) => void;
  targetLabel: (id: string) => string;
  /** Cues a fade can act on: id and label, in show order. */
  targets: { id: string; label: string }[];
  /** Put last in the header: the panel's fold button. */
  headerEnd?: ReactNode;
}) {
  const field = (path: string[], value: unknown) => onEdit({ kind: "field", cue: detail.id, path, value });
  const title = [detail.number, detail.name].filter(Boolean).join("  ") || `${detail.kind} cue`;
  const tabs = tabsFor(detail);
  // The tab chosen stays chosen from cue to cue, where the cue has it (as QLab does).
  const [tab, setTab] = useState<TabId>("basics");
  const active = tabs.some(([id]) => id === tab) ? tab : "basics";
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
        {headerEnd}
      </header>

      <div className="inspector-tabs" role="tablist" aria-label="Inspector tabs">
        {tabs.map(([id, label]) => (
          <button
            key={id}
            role="tab"
            aria-selected={id === active}
            className={id === active ? "inspector-tab active" : "inspector-tab"}
            onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>

      <div className="inspector-body" role="tabpanel">
        {active === "basics" && (
          <>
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
              {detail.target !== null && (
                <TargetField detail={detail} locked={locked} targets={targets} field={field} />
              )}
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
            </div>
            {detail.media && (
              <div className="inspector-file">
                <span className="muted">File</span> {detail.media.file ?? "(a source, not a file)"}
                {detail.playback?.length != null && (
                  <span className="muted"> · {lengthText(detail.playback.length)}</span>
                )}
                {detail.sound && (
                  <span className="muted">
                    {" · "}
                    {detail.sound.file_channels ? `${detail.sound.file_channels} channels` : "channels unknown"}
                  </span>
                )}
                {!locked && (
                  <button
                    className="quiet change-file"
                    disabled={!onChangeFile}
                    onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
                    onClick={onChangeFile}
                    title={onChangeFile ? "Choose another file for this cue" : "Stop the show to change the file"}
                  >
                    Change…
                  </button>
                )}
              </div>
            )}
            {(detail.wait !== null || detail.group_mode !== null) && (
              <WaitAndGroup detail={detail} locked={locked} field={field} />
            )}
            <div className="inspector-grid">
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
          </>
        )}
        {active === "fade" && (
          <Fade detail={detail} part="timing" locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
        )}
        {active === "time" && <Playback detail={detail} locked={locked} onProblem={onProblem} field={field} />}
        {active === "levels" &&
          (detail.fade ? (
            <Fade detail={detail} part="sound" locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
          ) : (
            <Sound detail={detail} locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
          ))}
        {active === "geometry" &&
          (detail.fade ? (
            <Fade detail={detail} part="picture" locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
          ) : (
            <Picture detail={detail} locked={locked} onProblem={onProblem} field={field} />
          ))}
        {active === "script" && (
          <div className="inspector-script">
            <pre className="script-code" aria-label="Script">
              {detail.code || "(empty)"}
            </pre>
            <div className="muted">Luau. Read-only here: edit scripts in cute's editor.</div>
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

type FieldEdit = (path: string[], value: unknown) => Promise<boolean>;

/** m:ss.s for a file's length. */
function lengthText(s: number): string {
  const m = Math.floor(s / 60);
  const rest = (s - m * 60).toFixed(1).padStart(4, "0");
  return `${m}:${rest}`;
}

/** A value as written: none (null) when it's the default, so the file stays as cute writes it. */
function unlessDefault<T>(value: T, fallback: T): T | null {
  return value === fallback ? null : value;
}

/** A duration field: seconds or "500ms", "1:23.5"; blank or the default removes it. */
function durationField(
  label: string,
  key: string,
  value: number | null,
  locked: boolean,
  field: FieldEdit,
  title: string,
  placeholder = "0",
) {
  return (
    <label>
      <span>{label}</span>
      <Field
        label={label}
        value={value === null ? "" : secondsText(value)}
        disabled={locked}
        className="short"
        placeholder={placeholder}
        title={title}
        onCommit={(t) => {
          const v = durationValue(t);
          return field([key], v === 0 ? null : v);
        }}
      />
    </label>
  );
}

/** A number field; `fallback` (the default) and blank remove it. */
function numberInput(
  label: string,
  key: string,
  value: number | null,
  fallback: number | null,
  locked: boolean,
  field: FieldEdit,
  onProblem: (text: string) => void,
  title: string,
  extra = "",
) {
  return (
    <label>
      <span>{label}</span>
      <Field
        label={label}
        value={value === null ? "" : String(Math.round(value * 1000) / 1000)}
        disabled={locked}
        className="short"
        placeholder={fallback === null ? "—" : String(fallback)}
        title={title}
        onCommit={(t) => {
          const n = parseNumber(t);
          if (n === undefined) {
            onProblem(`“${t}” isn't a number${extra}`);
            return false;
          }
          return field([key], n === null ? null : unlessDefault(n, fallback));
        }}
      />
    </label>
  );
}

const GROUP_MODES: [string, string][] = [
  ["timeline", "Timeline: start all"],
  ["start_first", "Start first"],
  ["start_first_and_enter", "Start first and enter"],
  ["start_random", "Start random"],
  ["playlist", "Playlist"],
];

/** A wait cue's duration; a group's mode. */
function WaitAndGroup({ detail, locked, field }: { detail: CueDetail; locked: boolean; field: FieldEdit }) {
  return (
    <div className="inspector-grid">
      {detail.wait !== null &&
        durationField("Duration", "duration", detail.wait, locked, field, "Seconds, or 500ms, 1:23.5")}
      {detail.group_mode !== null && (
        <label className="wide">
          <span>Mode</span>
          <select
            value={detail.group_mode}
            disabled={locked}
            aria-label="Group mode"
            title="What starting the group does with its cues"
            onChange={(e) => void field(["mode"], unlessDefault(e.target.value, "timeline"))}
          >
            {GROUP_MODES.map(([v, text]) => (
              <option key={v} value={v}>
                {text}
              </option>
            ))}
          </select>
        </label>
      )}
    </div>
  );
}

/** How a media cue plays its file: fades, and for sound and video where and how often. */
function Playback({
  detail,
  locked,
  onProblem,
  field,
}: {
  detail: CueDetail;
  locked: boolean;
  onProblem: (text: string) => void;
  field: FieldEdit;
}) {
  const media = detail.media!;
  const p = detail.playback;
  const pic = detail.picture;
  const timing = "Seconds, or 500ms, 1:23.5";
  return (
    <div className="inspector-playback">
      <div className="inspector-grid">
        {detail.kind === "image" &&
          pic &&
          durationField("Duration", "duration", pic.duration, locked, field, "Seconds it shows; blank: until stopped", "until stopped")}
        {p && (
          <>
            {durationField("Start", "start", p.start, locked, field, `${timing}: into the file`)}
            {durationField("End", "end", p.end, locked, field, `${timing}: into the file; blank: its end`, "end")}
          </>
        )}
        {durationField("Fade in", "fade_in", media.fade_in, locked, field, `${timing}: up from nothing`)}
        {durationField("Fade out", "fade_out", media.fade_out, locked, field, `${timing}: down to nothing at the end`)}
        {p && (
          <>
            <label>
              <span>Play count</span>
              <Field
                label="Play count"
                value={String(p.play_count)}
                disabled={locked || p.loop}
                className="short"
                placeholder="1"
                title={p.loop ? "It loops until stopped" : "How many times it plays through"}
                onCommit={(t) => {
                  const n = parseNumber(t);
                  if (n === undefined || (n !== null && (!Number.isInteger(n) || n < 1))) {
                    onProblem(`“${t}” isn't a play count: a whole number, 1 or more`);
                    return false;
                  }
                  return field(["play_count"], n === null ? null : unlessDefault(n, 1));
                }}
              />
            </label>
            {numberInput("Rate", "rate", p.rate, 1, locked, field, onProblem, "Playback speed: 1 is normal", " (1 is normal speed)")}
            <label className="check">
              <input
                type="checkbox"
                checked={p.loop}
                disabled={locked}
                onChange={(e) => void field(["loop"], e.target.checked ? true : null)}
              />
              <span>Loop</span>
            </label>
            <label
              className="check"
              title="Keep the pitch when the rate changes. Off, the pitch follows the rate, like a tape played faster or slower."
            >
              <input
                type="checkbox"
                checked={p.preserve_pitch}
                disabled={locked}
                onChange={(e) => void field(["preserve_pitch"], e.target.checked ? null : false)}
              />
              <span>Keep pitch</span>
            </label>
          </>
        )}
        {detail.kind === "video" && pic && (
          <label className="check">
            <input
              type="checkbox"
              checked={pic.hold_last_frame}
              disabled={locked}
              onChange={(e) => void field(["hold_last_frame"], e.target.checked ? true : null)}
            />
            <span>Hold the last frame</span>
          </label>
        )}
      </div>
    </div>
  );
}

const FITS: [string, string][] = [
  ["fit", "Fit (whole, keep shape)"],
  ["fill", "Fill (cover, may crop)"],
  ["stretch", "Stretch (cover exactly)"],
  ["none", "None (pixel for pixel)"],
];

/** Where and how a video or image shows. */
function Picture({
  detail,
  locked,
  onProblem,
  field,
}: {
  detail: CueDetail;
  locked: boolean;
  onProblem: (text: string) => void;
  field: FieldEdit;
}) {
  const pic = detail.picture!;
  const first = pic.stages[0]?.id ?? null;
  const known = pic.stage === null || pic.stages.some((s) => s.id === pic.stage);
  return (
    <div className="inspector-picture">
      <div className="inspector-grid">
        {pic.stages.length > 0 && (
          <label className="wide">
            <span>Stage</span>
            <select
              value={pic.stage ?? first ?? ""}
              disabled={locked}
              aria-label="Stage"
              onChange={(e) => void field(["stage"], unlessDefault(e.target.value, first))}
            >
              {!known && <option value={pic.stage ?? ""}>{pic.stage} (not in the show)</option>}
              {pic.stages.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name || s.id}
                </option>
              ))}
            </select>
          </label>
        )}
        <label>
          <span>Fit</span>
          <select
            value={pic.fit}
            disabled={locked}
            aria-label="Fit"
            onChange={(e) => void field(["fit"], unlessDefault(e.target.value, "fit"))}
          >
            {FITS.map(([v, text]) => (
              <option key={v} value={v}>
                {text}
              </option>
            ))}
          </select>
        </label>
        {numberInput("Opacity", "opacity", pic.opacity, 100, locked, field, onProblem, "0-100")}
        <label>
          <span>Position</span>
          <Field
            label="Position"
            value={pic.position[0] === 0 && pic.position[1] === 0 ? "" : `${pic.position[0]}, ${pic.position[1]}`}
            disabled={locked}
            className="short"
            placeholder="0, 0"
            title="x, y in pixels from the stage's center (y down)"
            onCommit={(t) => {
              const p = parsePair(t, false);
              if (p === undefined || typeof p === "number") {
                onProblem(`“${t}” isn't a position: x, y`);
                return false;
              }
              return field(["position"], p && (p.x !== 0 || p.y !== 0) ? p : null);
            }}
          />
        </label>
        <label>
          <span>Scale</span>
          <Field
            label="Scale"
            value={pic.scale[0] === 1 && pic.scale[1] === 1 ? "" : pairText(pic.scale)}
            disabled={locked}
            className="short"
            placeholder="1"
            title="One number, or x, y (1 is its size)"
            onCommit={(t) => {
              const s = parsePair(t, true);
              if (s === undefined) {
                onProblem(`“${t}” isn't a scale: a number, or x, y`);
                return false;
              }
              const one = s === 1 || (s !== null && typeof s === "object" && s.x === 1 && s.y === 1);
              return field(["scale"], one ? null : s);
            }}
          />
        </label>
        {numberInput("Rotation", "rotation", pic.rotation, 0, locked, field, onProblem, "Degrees clockwise")}
        {numberInput("Layer", "layer", pic.layer, null, locked, field, onProblem, "0-1000, higher on top; blank: the player's choice")}
      </div>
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

/** What a fade can move on its target: sound, pictures (or both, for a group). */
function fadeShows(fade: NonNullable<CueDetail["fade"]>): { sound: boolean; picture: boolean } {
  return {
    sound: fade.target_sound || fade.level !== null || fade.sends.length > 0 || fade.rate !== null,
    picture:
      fade.target_picture ||
      fade.opacity !== null ||
      fade.position !== null ||
      fade.scale !== null ||
      fade.rotation !== null,
  };
}

/** The cue a fade, start, stop or pause acts on. */
function TargetField({
  detail,
  locked,
  targets,
  field,
}: {
  detail: CueDetail;
  locked: boolean;
  targets: { id: string; label: string }[];
  field: FieldEdit;
}) {
  const choices = targets.filter((t) => t.id !== detail.id);
  const known = choices.some((t) => t.id === detail.target);
  return (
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
  );
}

/** A fade's fields, a part at a time: how it moves (timing), and what it
 * moves the target's sound and pictures to. */
function Fade({
  detail,
  part,
  locked,
  onEdit,
  onProblem,
  field,
}: {
  detail: CueDetail;
  part: "timing" | "sound" | "picture";
  locked: boolean;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
  field: (path: string[], value: unknown) => Promise<boolean>;
}) {
  const fade = detail.fade!;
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
  const shows = fadeShows(fade);
  return (
    <div className="inspector-fade">
      {part === "timing" && (
      <div className="inspector-grid">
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
        {!shows.sound && !shows.picture && <p className="muted small">Its target has nothing to fade.</p>}
      </div>
      )}

      {part === "sound" && (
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

      {part === "picture" && (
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
