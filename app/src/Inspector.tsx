// The inspector: the selected cue's fields, edited behind the Edit lock;
// with several selected, the fields they share (see Several.tsx).
import { useEffect, useRef, useState } from "react";
import type { Continue, CueDetail, EditRequest, Level, Matrix, OutputDetail, Send } from "./api";
import { keyCapture, keyLabel, keyName } from "./keys";
import {
  CuesContext,
  KEEP,
  LIMITS,
  all,
  amount,
  changed,
  differ,
  relative,
  seconds,
  useCues,
  type Limits,
} from "./Several";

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
export function durationValue(text: string): number | string | null {
  const t = text.trim();
  if (t === "") return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : t;
}

export function secondsText(s: number): string {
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
  mixed,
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
  /** The cues shown differ in it: blank, reading "Mixed", until something is typed. */
  mixed?: boolean;
}) {
  const shown = mixed ? "" : value;
  const [text, setText] = useState(shown);
  useEffect(() => setText(shown), [shown]);
  // What was last tried: Enter then leaving the box tries it once, not twice.
  const tried = useRef<string | null>(null);
  const latest = useRef(shown);
  latest.current = shown;
  const commit = () => {
    if (text === shown || text === tried.current) return;
    tried.current = text;
    const change = /^\s*[+-]=/.test(text);
    void Promise.resolve(onCommit(text)).then((kept) => {
      tried.current = null;
      // Back to the value: refused, or a change such as -=3, which doesn't stay in the box
      // (the new value comes with the edit).
      if (kept === false || change) setText(latest.current);
    });
  };
  const common = {
    value: text,
    disabled,
    className: mixed ? `${className ?? ""} mixed`.trim() : className,
    placeholder: mixed ? "Mixed" : placeholder,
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

type Value = number | "-inf" | null;

/**
 * A number field: what the cues share, or Mixed. Typed "+=N" or "-=N"
 * changes each cue from its own value (within `limits`; a cue with none,
 * or silent, is left as it is); anything else goes to `set`, as the
 * field reads a value.
 */
function NumberBox({
  label,
  path,
  read,
  text,
  set,
  write,
  limits,
  what,
  amountOf = amount,
  locked,
  onProblem,
  placeholder,
  title,
  ariaLabel,
}: {
  label: string;
  path: string[];
  read: (d: CueDetail) => Value;
  text: (v: Value) => string;
  set: (typed: string) => Kept;
  /** The value written for a changed number (none for its default). */
  write: (n: number) => unknown;
  limits: Limits;
  /** What follows += or -=, for the message when it doesn't read. */
  what: string;
  amountOf?: (t: string) => number | undefined;
  locked: boolean;
  onProblem: (text: string) => void;
  placeholder?: string;
  title?: string;
  ariaLabel?: string;
}) {
  const cues = useCues();
  return (
    <label>
      <span>{label}</span>
      <Field
        label={ariaLabel ?? label}
        value={text(read(cues.details[0]))}
        mixed={differ(cues.details, read)}
        disabled={locked}
        className="short"
        placeholder={placeholder}
        title={title ? `${title}. +=N or -=N changes each cue from its own value.` : undefined}
        onCommit={(typed) => {
          const by = relative(typed, amountOf);
          if (by === null) return set(typed);
          if (by === undefined) {
            onProblem(`“${typed}” isn't a change: += or -= then ${what}`);
            return false;
          }
          return cues.each(path, (d) => {
            const v = read(d);
            return v === null || v === "-inf" ? KEEP : write(changed(v, by, limits));
          });
        }}
      />
    </label>
  );
}

/** A checkbox for what the cues share; part-checked while they differ (a click sets them all). */
function CheckBox({
  label,
  read,
  onChange,
  locked,
  disabled,
  title,
}: {
  label: string;
  read: (d: CueDetail) => boolean;
  onChange: (checked: boolean) => void;
  locked: boolean;
  disabled?: boolean;
  title?: string;
}) {
  const cues = useCues();
  const mixed = differ(cues.details, read);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (box.current) box.current.indeterminate = mixed;
  }, [mixed]);
  return (
    <label className="check" title={title}>
      <input
        ref={box}
        type="checkbox"
        aria-label={label}
        checked={!mixed && read(cues.details[0])}
        disabled={locked || disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span>{label}</span>
    </label>
  );
}

/** For a select: the value the cues share, or "" while they differ (with a Mixed option to show it). */
function useChoice<T>(read: (d: CueDetail) => T): { value: T | ""; mixed: boolean } {
  return choiceOf(useCues().details, read);
}

function choiceOf<T>(details: CueDetail[], read: (d: CueDetail) => T): { value: T | ""; mixed: boolean } {
  const mixed = differ(details, read);
  return { value: mixed ? "" : read(details[0]), mixed };
}

function MixedOption({ mixed }: { mixed: boolean }) {
  return mixed ? (
    <option value="" disabled>
      Mixed
    </option>
  ) : null;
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

/** The tabs every one of several cues has (a script, read-only, only for one). */
function sharedTabs(details: CueDetail[]): [TabId, string][] {
  const each = details.map((d) => new Set(tabsFor(d).map(([id]) => id)));
  return tabsFor(details[0])
    .filter(([id]) => each.every((s) => s.has(id)) && (details.length === 1 || id !== "script"))
    .map(([id, label]): [TabId, string] =>
      // Loops are for sounds and videos: with an image among them, it's just Time.
      id === "time" && !all(details, (d) => d.playback) ? [id, "Time"] : [id, label],
    );
}

/** "2 audio, 1 video": the kinds of several cues. */
function kindsText(details: CueDetail[]): string {
  const counts = new Map<string, number>();
  for (const d of details) counts.set(d.kind, (counts.get(d.kind) ?? 0) + 1);
  return [...counts].map(([kind, n]) => `${n} ${kind}`).join(", ");
}

export function Inspector({
  details,
  locked,
  onEdit,
  onChangeFile,
  onProblem,
  targetLabel,
  targets,
  onShortcut,
}: {
  /** The cue shown, or several selected together (their shared fields). */
  details: CueDetail[];
  /** The Edit lock is on: fields show, but can't be changed. */
  locked: boolean;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  /** Choose another file for a media cue; none while it can't be (the show runs). */
  onChangeFile?: () => void;
  onProblem: (text: string) => void;
  targetLabel: (id: string) => string;
  /** Cues a fade can act on: id and label, in show order. */
  targets: { id: string; label: string }[];
  /** Set (null: remove) a cue's keyboard shortcut; none: not shown (several cues). */
  onShortcut?: (cue: string, key: string | null) => void;
}) {
  const detail = details[0];
  const several = details.length > 1;
  const ids = details.map((d) => d.id);
  // A change goes to every cue shown, as one undo.
  const field = (path: string[], value: unknown) =>
    several
      ? onEdit({ kind: "field_all", cues: ids, path, value })
      : onEdit({ kind: "field", cue: detail.id, path, value });
  const each = (path: string[], value: (d: CueDetail) => unknown): Promise<boolean> => {
    const values = details.flatMap((d) => {
      const v = value(d);
      return v === KEEP ? [] : [{ cue: d.id, value: v }];
    });
    if (values.length === 0) return Promise.resolve(true);
    if (values.length === 1) return onEdit({ kind: "field", cue: values[0].cue, path, value: values[0].value });
    return onEdit({ kind: "field_each", path, values });
  };
  const title = several
    ? `${details.length} cues selected`
    : [detail.number, detail.name].filter(Boolean).join("  ") || `${detail.kind} cue`;
  const tabs = sharedTabs(details);
  // The tab chosen stays chosen from cue to cue, where the cue has it (as QLab does).
  const [tab, setTab] = useState<TabId>("basics");
  const active = tabs.some(([id]) => id === tab) ? tab : "basics";
  const timing = "Seconds, or 500ms, 1:23.5";
  const continueChoice = choiceOf(details, (d) => d.continue);
  return (
    <CuesContext.Provider value={{ details, each }}>
    <section className={locked ? "inspector locked" : "inspector"} aria-label="Inspector">
      <header className="inspector-head">
        <strong>{title}</strong>
        <span className="muted">{several ? kindsText(details) : detail.kind}</span>
        {!several && detail.target && <span className="muted">→ {targetLabel(detail.target)}</span>}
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
              {/* A number or a name is the cue's own: one at a time. */}
              {!several && (
                <>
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
                </>
              )}
              {details.every((d) => d.target !== null) && (
                <TargetField locked={locked} targets={targets} field={field} />
              )}
              <NumberBox
                label="Pre-wait"
                path={["pre_wait"]}
                read={(d) => d.pre_wait}
                text={(v) => (typeof v === "number" ? secondsText(v) : "")}
                set={(t) => field(["pre_wait"], durationValue(t))}
                write={(n) => (n === 0 ? null : n)}
                limits={LIMITS.time}
                what="seconds"
                amountOf={seconds}
                locked={locked}
                onProblem={onProblem}
                placeholder="0"
                title={timing}
              />
              <NumberBox
                label="Post-wait"
                path={["post_wait"]}
                read={(d) => d.post_wait}
                text={(v) => (typeof v === "number" ? secondsText(v) : "")}
                set={(t) => field(["post_wait"], durationValue(t))}
                write={(n) => (n === 0 ? null : n)}
                limits={LIMITS.time}
                what="seconds"
                amountOf={seconds}
                locked={locked}
                onProblem={onProblem}
                placeholder="0"
                title={timing}
              />
              <label>
                <span>Continue</span>
                <select
                  value={continueChoice.value}
                  disabled={locked}
                  aria-label="Continue"
                  onChange={(e) => {
                    const v = e.target.value as Continue;
                    void field(["continue"], v === "none" ? null : v);
                  }}
                >
                  <MixedOption mixed={continueChoice.mixed} />
                  <option value="none">None</option>
                  <option value="auto_continue">Auto-continue</option>
                  <option value="auto_follow">Auto-follow</option>
                </select>
              </label>
              <CheckBox
                label="Armed"
                read={(d) => d.armed}
                locked={locked}
                onChange={(on) => void field(["armed"], on ? null : false)}
              />
              {!several && onShortcut && (
                <ShortcutBox
                  keys={detail.hotkeys}
                  locked={locked}
                  onSet={(key) => onShortcut(detail.id, key)}
                />
              )}
            </div>
            {!several && detail.media && (
              <div className="inspector-file">
                <span className="muted">File</span> {detail.media.file ?? "(a source, not a file)"}
                {detail.playback?.length != null && (
                  <span className="muted"> · {lengthText(detail.playback.length)}</span>
                )}
                {detail.sound && (
                  <span className="muted">
                    {" · "}
                    {detail.sound.file_channels
                      ? `${detail.sound.file_channels} channel${detail.sound.file_channels === 1 ? "" : "s"}`
                      : "channels unknown"}
                  </span>
                )}
                {/* Always laid out, only hidden while locked: unlocking mustn't move the row. */}
                <button
                  className={locked ? "quiet change-file held" : "quiet change-file"}
                  disabled={locked || !onChangeFile}
                  aria-hidden={locked}
                  tabIndex={locked ? -1 : undefined}
                  onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
                  onClick={onChangeFile}
                  title={onChangeFile ? "Choose another file for this cue" : "Stop the show to change the file"}
                >
                  Change…
                </button>
              </div>
            )}
            {(all(details, (d) => d.wait) || all(details, (d) => d.group_mode)) && (
              <WaitAndGroup locked={locked} field={field} onProblem={onProblem} />
            )}
            <div className="inspector-grid">
              <label className="full">
                <span>Notes</span>
                <Field
                  label="Notes"
                  value={detail.notes}
                  mixed={differ(details, (d) => d.notes)}
                  disabled={locked}
                  multiline
                  title="Ctrl+Enter or click away to keep"
                  onCommit={(t) => field(["notes"], t.trim() === "" ? null : t)}
                />
              </label>
            </div>
            {several && (
              <p className="muted small">
                Changes go to all {details.length} cues, as one undo; +=N or -=N in a number changes each from its own
                value. Number, name, file and sends are each cue's own: click a cue to change them.
              </p>
            )}
          </>
        )}
        {active === "fade" && (
          <Fade part="timing" locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
        )}
        {active === "time" && <Playback locked={locked} onProblem={onProblem} field={field} />}
        {active === "levels" &&
          (detail.fade ? (
            <Fade part="sound" locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
          ) : (
            <Sound locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
          ))}
        {active === "geometry" &&
          (detail.fade ? (
            <Fade part="picture" locked={locked} onEdit={onEdit} onProblem={onProblem} field={field} />
          ) : (
            <Picture locked={locked} onProblem={onProblem} field={field} />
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
    </CuesContext.Provider>
  );
}

/** A level field (dB, or -inf), as the cues share it; `+=3` and `-=3` trim each. */
function LevelBox({
  label,
  ariaLabel,
  read,
  set,
  blank,
  locked,
  onProblem,
  title,
}: {
  label: string;
  ariaLabel?: string;
  read: (d: CueDetail) => Level | null;
  /** The level typed (null: blank); false if it wasn't kept. */
  set: (level: Level | null) => Kept;
  /** A blank box: allowed (a fade's level not faded), or what it reads instead. */
  blank: string;
  locked: boolean;
  onProblem: (text: string) => void;
  title: string;
}) {
  return (
    <NumberBox
      label={label}
      ariaLabel={ariaLabel}
      path={["level"]}
      read={read}
      text={(v) => (v === null ? "" : levelText(v))}
      set={(t) => {
        const l = parseLevel(t);
        if (l === undefined) {
          onProblem(`“${t}” isn't a level: dB, or -inf`);
          return false;
        }
        return set(l);
      }}
      write={(n) => n}
      limits={LIMITS.level}
      what="dB"
      locked={locked}
      onProblem={onProblem}
      placeholder={blank}
      title={title}
    />
  );
}

function Sound({
  locked,
  onEdit,
  onProblem,
  field,
}: {
  locked: boolean;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
  field: (path: string[], value: unknown) => Promise<boolean>;
}) {
  const { details } = useCues();
  const detail = details[0];
  const sound = detail.sound!;
  const several = details.length > 1;
  return (
    <div className="inspector-sound">
      <div className="inspector-grid">
        <LevelBox
          label="Level"
          read={(d) => d.sound!.level}
          set={(l) => field(["level"], l === 0 || l === null ? null : l)}
          blank="0"
          locked={locked}
          onProblem={onProblem}
          title="dB (+24 at most), or -inf for silent"
        />
        {!several && (
          <span className="muted small">
            {sound.file_channels ? `${sound.file_channels}-channel file` : "file channels unknown"}
          </span>
        )}
      </div>
      {several ? (
        <p className="muted small">Sends are each cue's own: click a cue to change its outputs.</p>
      ) : (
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
      )}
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

/** A duration field: seconds or "500ms", "1:23.5"; blank or 0 removes it (null: none set). */
function DurationBox({
  label,
  name,
  read,
  locked,
  field,
  onProblem,
  title,
  placeholder = "0",
}: {
  label: string;
  name: string;
  read: (d: CueDetail) => number | null;
  locked: boolean;
  field: FieldEdit;
  onProblem: (text: string) => void;
  title: string;
  placeholder?: string;
}) {
  return (
    <NumberBox
      label={label}
      path={[name]}
      read={read}
      text={(v) => (typeof v === "number" ? secondsText(v) : "")}
      set={(t) => {
        const v = durationValue(t);
        return field([name], v === 0 ? null : v);
      }}
      write={(n) => (n === 0 ? null : n)}
      limits={LIMITS.time}
      what="seconds"
      amountOf={seconds}
      locked={locked}
      onProblem={onProblem}
      placeholder={placeholder}
      title={title}
    />
  );
}

/** A number field; `fallback` (the default) and blank remove it. */
function NumberInput({
  label,
  name,
  read,
  fallback,
  limits,
  locked,
  field,
  onProblem,
  title,
  extra = "",
}: {
  label: string;
  name: string;
  read: (d: CueDetail) => number | null;
  fallback: number | null;
  limits: Limits;
  locked: boolean;
  field: FieldEdit;
  onProblem: (text: string) => void;
  title: string;
  extra?: string;
}) {
  return (
    <NumberBox
      label={label}
      path={[name]}
      read={read}
      text={(v) => (typeof v === "number" ? String(Math.round(v * 1000) / 1000) : "")}
      set={(t) => {
        const n = parseNumber(t);
        if (n === undefined) {
          onProblem(`“${t}” isn't a number${extra}`);
          return false;
        }
        return field([name], n === null ? null : unlessDefault(n, fallback));
      }}
      write={(n) => unlessDefault(n, fallback)}
      limits={limits}
      what="a number"
      locked={locked}
      onProblem={onProblem}
      placeholder={fallback === null ? "—" : String(fallback)}
      title={title}
    />
  );
}

const GROUP_MODES: [string, string][] = [
  ["timeline", "Timeline: start all"],
  ["start_first", "Start first"],
  ["start_first_and_enter", "Start first and enter"],
  ["start_random", "Start random"],
  ["playlist", "Playlist"],
];

/** A wait cue's duration; a group's mode (shown when every cue has it). */
function WaitAndGroup({
  locked,
  field,
  onProblem,
}: {
  locked: boolean;
  field: FieldEdit;
  onProblem: (text: string) => void;
}) {
  const { details } = useCues();
  const mode = useChoice((d) => d.group_mode);
  return (
    <div className="inspector-grid">
      {all(details, (d) => d.wait) && (
        <DurationBox
          label="Duration"
          name="duration"
          read={(d) => d.wait}
          locked={locked}
          field={field}
          onProblem={onProblem}
          title="Seconds, or 500ms, 1:23.5"
        />
      )}
      {all(details, (d) => d.group_mode) && (
        <label className="wide">
          <span>Mode</span>
          <select
            value={mode.value ?? ""}
            disabled={locked}
            aria-label="Group mode"
            title="What starting the group does with its cues"
            onChange={(e) => void field(["mode"], unlessDefault(e.target.value, "timeline"))}
          >
            <MixedOption mixed={mode.mixed} />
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
  locked,
  onProblem,
  field,
}: {
  locked: boolean;
  onProblem: (text: string) => void;
  field: FieldEdit;
}) {
  const { details } = useCues();
  // Each part shows when every cue has it: sounds and videos play a file through; images show for a while.
  const playback = all(details, (d) => d.playback);
  const images = details.every((d) => d.kind === "image" && d.picture);
  const videos = details.every((d) => d.kind === "video" && d.picture);
  const timing = "Seconds, or 500ms, 1:23.5";
  const boxes = { locked, field, onProblem };
  const allLoop = playback && details.every((d) => d.playback!.loop);
  return (
    <div className="inspector-playback">
      <div className="inspector-grid">
        {images && (
          <DurationBox
            label="Duration"
            name="duration"
            read={(d) => d.picture!.duration}
            title="Seconds it shows; blank: until stopped"
            placeholder="until stopped"
            {...boxes}
          />
        )}
        {playback && (
          <>
            <DurationBox label="Start" name="start" read={(d) => d.playback!.start} title={`${timing}: into the file`} {...boxes} />
            <DurationBox
              label="End"
              name="end"
              read={(d) => d.playback!.end}
              title={`${timing}: into the file; blank: its end`}
              placeholder="end"
              {...boxes}
            />
          </>
        )}
        <DurationBox label="Fade in" name="fade_in" read={(d) => d.media!.fade_in} title={`${timing}: up from nothing`} {...boxes} />
        <DurationBox
          label="Fade out"
          name="fade_out"
          read={(d) => d.media!.fade_out}
          title={`${timing}: down to nothing at the end`}
          {...boxes}
        />
        {playback && (
          <>
            <NumberBox
              label="Play count"
              path={["play_count"]}
              read={(d) => d.playback!.play_count}
              text={(v) => (typeof v === "number" ? String(v) : "")}
              set={(t) => {
                const n = parseNumber(t);
                if (n === undefined || (n !== null && (!Number.isInteger(n) || n < 1))) {
                  onProblem(`“${t}” isn't a play count: a whole number, 1 or more`);
                  return false;
                }
                return field(["play_count"], n === null ? null : unlessDefault(n, 1));
              }}
              write={(n) => unlessDefault(n, 1)}
              limits={LIMITS.play_count}
              what="a whole number"
              locked={locked || allLoop}
              onProblem={onProblem}
              placeholder="1"
              title={allLoop ? "It loops until stopped" : "How many times it plays through"}
            />
            <NumberInput
              label="Rate"
              name="rate"
              read={(d) => d.playback!.rate}
              fallback={1}
              limits={LIMITS.rate}
              title="Playback speed: 1 is normal"
              extra=" (1 is normal speed)"
              {...boxes}
            />
            <CheckBox
              label="Loop"
              read={(d) => d.playback!.loop}
              locked={locked}
              onChange={(on) => void field(["loop"], on ? true : null)}
            />
            <CheckBox
              label="Keep pitch"
              read={(d) => d.playback!.preserve_pitch}
              locked={locked}
              title="Keep the pitch when the rate changes. Off, the pitch follows the rate, like a tape played faster or slower."
              onChange={(on) => void field(["preserve_pitch"], on ? null : false)}
            />
          </>
        )}
        {videos && (
          <CheckBox
            label="Hold the last frame"
            read={(d) => d.picture!.hold_last_frame}
            locked={locked}
            onChange={(on) => void field(["hold_last_frame"], on ? true : null)}
          />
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
  locked,
  onProblem,
  field,
}: {
  locked: boolean;
  onProblem: (text: string) => void;
  field: FieldEdit;
}) {
  const { details } = useCues();
  const pic = details[0].picture!;
  const first = pic.stages[0]?.id ?? null;
  const stage = useChoice((d) => d.picture!.stage ?? first ?? "");
  const fit = useChoice((d) => d.picture!.fit);
  const known = stage.mixed || stage.value === "" || pic.stages.some((s) => s.id === stage.value);
  const boxes = { locked, field, onProblem };
  return (
    <div className="inspector-picture">
      <div className="inspector-grid">
        {pic.stages.length > 0 && (
          <label className="wide">
            <span>Stage</span>
            <select
              value={stage.value}
              disabled={locked}
              aria-label="Stage"
              onChange={(e) => void field(["stage"], unlessDefault(e.target.value, first))}
            >
              <MixedOption mixed={stage.mixed} />
              {!known && <option value={stage.value}>{stage.value} (not in the show)</option>}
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
            value={fit.value}
            disabled={locked}
            aria-label="Fit"
            onChange={(e) => void field(["fit"], unlessDefault(e.target.value, "fit"))}
          >
            <MixedOption mixed={fit.mixed} />
            {FITS.map(([v, text]) => (
              <option key={v} value={v}>
                {text}
              </option>
            ))}
          </select>
        </label>
        <NumberInput
          label="Opacity"
          name="opacity"
          read={(d) => d.picture!.opacity}
          fallback={100}
          limits={LIMITS.opacity}
          title="0-100"
          {...boxes}
        />
        <label>
          <span>Position</span>
          <Field
            label="Position"
            value={pic.position[0] === 0 && pic.position[1] === 0 ? "" : `${pic.position[0]}, ${pic.position[1]}`}
            mixed={differ(details, (d) => d.picture!.position)}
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
            mixed={differ(details, (d) => d.picture!.scale)}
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
        <NumberInput
          label="Rotation"
          name="rotation"
          read={(d) => d.picture!.rotation}
          fallback={0}
          limits={LIMITS.any}
          title="Degrees clockwise"
          {...boxes}
        />
        <NumberInput
          label="Layer"
          name="layer"
          read={(d) => d.picture!.layer}
          fallback={null}
          limits={LIMITS.layer}
          title="0-1000, higher on top; blank: the player's choice"
          {...boxes}
        />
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

/** The cue a fade, start, stop or pause acts on (several: one target for all). */
function TargetField({
  locked,
  targets,
  field,
}: {
  locked: boolean;
  targets: { id: string; label: string }[];
  field: FieldEdit;
}) {
  const { details } = useCues();
  const target = useChoice((d) => d.target ?? "");
  // A cue can't act on itself.
  const choices = targets.filter((t) => !details.some((d) => d.id === t.id));
  const known = target.mixed || choices.some((t) => t.id === target.value);
  return (
    <label className="wide">
      <span>Target</span>
      <select
        value={target.value}
        disabled={locked}
        aria-label="Target"
        onChange={(e) => void field(["target"], e.target.value)}
      >
        <MixedOption mixed={target.mixed} />
        {!known && <option value={target.value}>{target.value || "(none)"} (not in the show)</option>}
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
  part,
  locked,
  onEdit,
  onProblem,
  field,
}: {
  part: "timing" | "sound" | "picture";
  locked: boolean;
  onEdit: (edit: EditRequest) => Promise<boolean>;
  onProblem: (text: string) => void;
  field: (path: string[], value: unknown) => Promise<boolean>;
}) {
  const { details } = useCues();
  const detail = details[0];
  const fade = detail.fade!;
  const several = details.length > 1;
  const curve = useChoice((d) => d.fade!.curve);
  const mode = useChoice((d) => (d.fade!.relative ? "relative" : "absolute"));
  /** A field holding a number, or nothing ("" removes it: not faded; += leaves those alone). */
  const numberField = (
    label: string,
    key: string,
    read: (f: NonNullable<CueDetail["fade"]>) => number | null,
    limits: Limits,
    title: string,
    extra = "",
  ) => (
    <NumberBox
      label={label}
      path={[key]}
      read={(d) => read(d.fade!)}
      text={(v) => (typeof v === "number" ? String(v) : "")}
      set={(t) => {
        const n = parseNumber(t);
        if (n === undefined) {
          onProblem(`“${t}” isn't a number${extra}`);
          return false;
        }
        return field([key], n);
      }}
      write={(n) => n}
      limits={limits}
      what="a number"
      locked={locked}
      onProblem={onProblem}
      placeholder="—"
      title={title}
    />
  );
  const shows = fadeShows(fade);
  return (
    <div className="inspector-fade">
      {part === "timing" && (
      <div className="inspector-grid">
        <NumberBox
          label="Duration"
          path={["duration"]}
          read={(d) => d.fade!.duration}
          text={(v) => (typeof v === "number" ? String(Math.round(v * 1000) / 1000) : "")}
          set={(t) => field(["duration"], durationValue(t))}
          write={(n) => n}
          limits={LIMITS.time}
          what="seconds"
          amountOf={seconds}
          locked={locked}
          onProblem={onProblem}
          title="Seconds, or 500ms, 1:23.5 (blank: 5 s)"
        />
        <label>
          <span>Curve</span>
          <select
            value={curve.value}
            disabled={locked}
            aria-label="Curve"
            onChange={(e) => void field(["curve"], e.target.value === "s_curve" ? null : e.target.value)}
          >
            <MixedOption mixed={curve.mixed} />
            <option value="s_curve">S-curve</option>
            <option value="linear">Linear</option>
          </select>
        </label>
        <label>
          <span>Mode</span>
          <select
            value={mode.value}
            disabled={locked}
            aria-label="Mode"
            title="Absolute: to these values. Relative: by them (levels added, scale multiplied)."
            onChange={(e) => void field(["mode"], e.target.value === "relative" ? "relative" : null)}
          >
            <MixedOption mixed={mode.mixed} />
            <option value="absolute">To (absolute)</option>
            <option value="relative">By (relative)</option>
          </select>
        </label>
        <CheckBox
          label="Stop the target when done"
          read={(d) => d.fade!.stop_target_when_done}
          locked={locked}
          onChange={(on) => void field(["stop_target_when_done"], on ? true : null)}
        />
        {!several && !shows.sound && !shows.picture && <p className="muted small">Its target has nothing to fade.</p>}
      </div>
      )}

      {part === "sound" && (
        <>
          <div className="inspector-grid fade-targets">
            <LevelBox
              label="Level"
              ariaLabel="Fade level"
              read={(d) => d.fade!.level}
              set={(l) => field(["level"], l)}
              blank="—"
              locked={locked}
              onProblem={onProblem}
              title="dB, or -inf to fade out; blank: the level isn't faded"
            />
            {numberField("Rate", "rate", (f) => f.rate, LIMITS.rate, "Playback speed, 1 is normal; blank: not faded", " (1 is normal speed)")}
            <span className="muted small">Blank: not faded.</span>
          </div>
          {several ? (
            <p className="muted small">Sends are each fade's own: click a fade to change the sends it moves.</p>
          ) : (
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
          )}
        </>
      )}

      {part === "picture" && (
        <div className="inspector-grid fade-targets">
          {numberField("Opacity", "opacity", (f) => f.opacity, LIMITS.opacity, "0-100; blank: not faded")}
          {numberField("Rotation", "rotation", (f) => f.rotation, LIMITS.any, "Degrees clockwise; blank: not faded")}
          <label>
            <span>Position</span>
            <Field
              label="Position"
              value={pairText(fade.position)}
              mixed={differ(details, (d) => d.fade!.position)}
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
              mixed={differ(details, (d) => d.fade!.scale)}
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

/**
 * A cue's keyboard shortcut: click, then press the keys. Esc still stops
 * all (from anywhere), and leaves the shortcut as it was; so does clicking
 * away. Extra shortcuts written in the show file are kept, and noted.
 */
function ShortcutBox({
  keys,
  locked,
  onSet,
}: {
  keys: string[];
  locked: boolean;
  onSet: (key: string | null) => void;
}) {
  const [waiting, setWaiting] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!waiting) return;
    keyCapture.active = true;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setWaiting(false);
        return;
      }
      const name = keyName(e);
      if (!name) return; // a modifier alone: wait for the key
      e.preventDefault();
      e.stopPropagation();
      setWaiting(false);
      onSet(name);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      keyCapture.active = false;
      window.removeEventListener("keydown", onKey, true);
    };
  }, [waiting, onSet]);
  useEffect(() => {
    if (locked) setWaiting(false);
  }, [locked]);
  const key = keys[0] ?? null;
  return (
    <label className="shortcut">
      <span>Shortcut</span>
      <span className="shortcut-row">
        <button
          ref={button}
          type="button"
          aria-label="Shortcut"
          className={waiting ? "shortcut-key waiting" : key ? "shortcut-key" : "shortcut-key none"}
          disabled={locked}
          title="Click, then press the keys that start this cue (Esc or clicking away: keep it as it is)"
          onClick={() => setWaiting((w) => !w)}
          onBlur={() => setWaiting(false)}
        >
          {waiting ? "Press a key…" : key ? keyLabel(key) : "None"}
        </button>
        {key && !locked && !waiting && (
          <button
            type="button"
            className="quiet shortcut-clear"
            aria-label="Remove shortcut"
            title="Remove the shortcut"
            onMouseDown={(e) => e.preventDefault()} // keep focus off: Space stays GO
            onClick={() => onSet(null)}
          >
            ×
          </button>
        )}
      </span>
      {keys.length > 1 && (
        <span className="muted small">Also {keys.slice(1).map(keyLabel).join(", ")} (from the show file)</span>
      )}
    </label>
  );
}