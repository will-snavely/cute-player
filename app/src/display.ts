// A display window: draws its part of a stage from the video output's
// messages (crates/cute-video). Pictures are HTML video and image elements,
// placed with CSS; videos are muted (the mixer plays their sound) and kept
// with the show's clock by small speed changes, or a jump when far off.
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

interface Stage {
  id: string;
  name: string;
  width: number;
  height: number;
}
interface Display {
  id: string;
  name: string;
  stage: string;
  region: [number, number, number, number];
}
interface Picture {
  cue: string;
  label: string;
  video: boolean;
  src: string;
  stage: string;
  layer: number;
  opacity: number;
  fit: "fit" | "fill" | "stretch" | "none";
  x: number;
  y: number;
  scale_x: number;
  scale_y: number;
  rotation: number;
  start: number;
}
/** How a picture looks: its placement, as fades move it. */
interface Look {
  opacity: number;
  x: number;
  y: number;
  scale_x: number;
  scale_y: number;
  rotation: number;
}
type Message =
  | { type: "setup"; stages: Stage[]; displays: Display[]; pictures: Picture[] }
  | { type: "show"; cue: string; at: number; position: number; rate: number; order: number; look: Look }
  | { type: "look"; cue: string; at: number; look: Look }
  | { type: "pause"; cue: string; at: number; position: number }
  | { type: "resume"; cue: string; at: number; position: number; rate: number }
  | { type: "fade_out"; cue: string; at: number; duration: number }
  | { type: "hide"; cue: string; at: number }
  | { type: "sync"; videos: { cue: string; position: number; rate: number }[] };
interface Batch {
  now: number;
  messages: Message[];
}

const win = getCurrentWebviewWindow();
const displayId = win.label.replace(/^display-/, "");
const region = document.getElementById("region") as HTMLDivElement;
const stageEl = document.getElementById("stage") as HTMLDivElement;
const note = document.getElementById("note") as HTMLDivElement;

// Problems are written small in a corner of preview windows; a window that
// fills its screen is the audience's, so it shows nothing but pictures (the
// operator hears of problems in the main window).
function fillsScreen() {
  return innerWidth >= screen.width - 1 && innerHeight >= screen.height - 1;
}
function placeNote() {
  note.hidden = fillsScreen();
}
addEventListener("resize", placeNote);
placeNote();

// --- The show's clock, as heard -------------------------------------------
// Each batch says what time it was sent at. Delivery only ever makes a batch
// late, so the best estimate of the offset is the largest seen lately.
let offset: number | null = null;
let samples: [number, number][] = [];

function heard(now: number) {
  const p = performance.now() / 1000;
  samples.push([p, now - p]);
  samples = samples.filter(([t]) => p - t < 3);
  offset = Math.max(...samples.map(([, o]) => o));
}

function clock(): number {
  return performance.now() / 1000 + (offset ?? 0);
}

// --- What this display shows ----------------------------------------------
interface Shown {
  picture: Picture;
  el: HTMLVideoElement | HTMLImageElement;
  playing: boolean;
  rate: number;
  timers: number[];
  /** How far off the show's clock it was at the last sync (seconds; + is behind). */
  error?: number;
  /** Just started: its first sync measures how long starting took. */
  fresh?: boolean;
  /** Keyframes of its look, by time. It moves straight from one to the next,
   *  except into a `jump` (a fresh start), and stays after the last. */
  keys: Key[];
  /** A stop all's fade to black, on top of its look. */
  fade: { at: number; duration: number } | null;
  /** The style last drawn, to skip redrawing what hasn't changed. */
  drawn: string;
}
interface Key {
  at: number;
  look: Look;
  jump?: boolean;
}

// A video takes a moment to get going after play(); start that far in to be
// on time. Learned from each video's first sync.
let startLag = 0.1;
const pictures = new Map<string, Shown>();
// For looking in from a debugger: the clock and what's shown.
(window as unknown as { cuteDisplay: object }).cuteDisplay = { clock, pictures, startLag: () => startLag };
let display: Display | null = null;
let stage: Stage | null = null;

function layout() {
  if (!display || !stage) return;
  const [rx, ry, rw, rh] = display.region;
  const k = Math.min(window.innerWidth / rw, window.innerHeight / rh);
  region.style.width = `${rw}px`;
  region.style.height = `${rh}px`;
  region.style.left = `${(window.innerWidth - rw * k) / 2}px`;
  region.style.top = `${(window.innerHeight - rh * k) / 2}px`;
  region.style.transform = `scale(${k})`;
  stageEl.style.left = `${-rx}px`;
  stageEl.style.top = `${-ry}px`;
  stageEl.style.width = `${stage.width}px`;
  stageEl.style.height = `${stage.height}px`;
}
window.addEventListener("resize", layout);

const FIT = { fit: "contain", fill: "cover", stretch: "fill", none: "none" } as const;

function setup(m: Extract<Message, { type: "setup" }>) {
  for (const p of pictures.values()) {
    p.timers.forEach(clearTimeout);
    if (p.el instanceof HTMLVideoElement) {
      p.el.pause();
      p.el.removeAttribute("src");
      p.el.load();
    }
  }
  pictures.clear();
  stageEl.replaceChildren();
  display = m.displays.find((d) => d.id === displayId) ?? null;
  stage = m.stages.find((s) => s.id === display?.stage) ?? null;
  if (!display || !stage) {
    note.textContent = `No display "${displayId}" in this show.`;
    return;
  }
  note.textContent = "";
  for (const picture of m.pictures) {
    if (picture.stage !== stage.id) continue;
    const el = picture.video ? document.createElement("video") : document.createElement("img");
    if (el instanceof HTMLVideoElement) {
      el.muted = true;
      el.playsInline = true;
      el.preload = "auto";
      el.addEventListener("loadedmetadata", () => {
        if (el.paused && el.style.visibility !== "visible") el.currentTime = picture.start;
      });
      el.addEventListener("error", () => problem(picture, el));
    } else {
      el.decoding = "async";
      el.addEventListener("error", () => problem(picture, el));
    }
    el.src = convertFileSrc(picture.src);
    el.style.width = `${stage.width}px`;
    el.style.height = `${stage.height}px`;
    el.style.objectFit = FIT[picture.fit];
    el.dataset.cue = picture.cue;
    stageEl.appendChild(el);
    const shown: Shown = {
      picture,
      el,
      playing: false,
      rate: 1,
      timers: [],
      keys: [{ at: -Infinity, look: picture }],
      fade: null,
      drawn: "",
    };
    draw(shown, -Infinity);
    pictures.set(picture.cue, shown);
  }
  layout();
}

// --- Looks: keyframes in, a frame drawn at a time ---------------------------
function addKey(p: Shown, key: Key) {
  let i = p.keys.length;
  while (i > 0 && p.keys[i - 1].at > key.at) i--;
  p.keys.splice(i, 0, key);
}

function lookAt(p: Shown, t: number): Look {
  const keys = p.keys;
  let i = 0;
  while (i + 1 < keys.length && keys[i + 1].at <= t) i++;
  if (i > 0) keys.splice(0, i); // passed: keep the one in force
  const a = keys[0];
  const b = keys[1];
  if (!b || b.jump || t <= a.at) return a.look;
  const k = (t - a.at) / (b.at - a.at);
  const mix = (u: number, v: number) => u + (v - u) * k;
  return {
    opacity: mix(a.look.opacity, b.look.opacity),
    x: mix(a.look.x, b.look.x),
    y: mix(a.look.y, b.look.y),
    scale_x: mix(a.look.scale_x, b.look.scale_x),
    scale_y: mix(a.look.scale_y, b.look.scale_y),
    rotation: mix(a.look.rotation, b.look.rotation),
  };
}

function draw(p: Shown, t: number) {
  const look = lookAt(p, t);
  let opacity = look.opacity;
  if (p.fade && t > p.fade.at) {
    opacity *= p.fade.duration > 0 ? Math.max(0, 1 - (t - p.fade.at) / p.fade.duration) : 0;
  }
  const transform =
    `translate(${look.x}px, ${look.y}px) rotate(${look.rotation}deg) ` +
    `scale(${look.scale_x}, ${look.scale_y})`;
  const style = `${opacity}|${transform}`;
  if (style === p.drawn) return;
  p.drawn = style;
  p.el.style.opacity = String(opacity);
  p.el.style.transform = transform;
}

function frame() {
  const t = clock();
  for (const p of pictures.values()) if (p.el.style.visibility === "visible") draw(p, t);
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);

function problem(picture: Picture, el: HTMLVideoElement | HTMLImageElement) {
  const media = el instanceof HTMLVideoElement ? el.error?.message || "can't play it" : "can't show it";
  note.textContent = `${picture.label}: ${media}`;
  void invoke("display_problem", { message: `${picture.label}: ${media} (${picture.src})` }).catch(() => {});
}

/** Run `fn` when the show reaches `at` (as heard), with how late that is. */
function when(p: Shown, at: number, fn: (late: number) => void) {
  const wait = at - clock();
  if (wait <= 0.002) {
    fn(Math.max(0, -wait));
    return;
  }
  const timer = window.setTimeout(() => {
    p.timers = p.timers.filter((t) => t !== timer);
    fn(Math.max(0, clock() - at));
  }, wait * 1000);
  p.timers.push(timer);
}

function seek(v: HTMLVideoElement, position: number) {
  if (Number.isFinite(v.duration)) position = Math.min(position, v.duration);
  v.currentTime = Math.max(0, position);
}

function play(p: Shown, position: number, rate: number) {
  p.playing = true;
  p.rate = rate;
  if (p.el instanceof HTMLVideoElement) {
    seek(p.el, position);
    p.el.playbackRate = rate;
    void p.el.play().catch(() => {});
  }
}

function apply(m: Message) {
  if (m.type === "setup") return setup(m);
  if (m.type === "sync") {
    for (const v of m.videos) {
      const p = pictures.get(v.cue);
      if (!p || !p.playing || !(p.el instanceof HTMLVideoElement) || p.el.seeking) continue;
      const expected = v.position;
      const error = expected - p.el.currentTime;
      p.error = error;
      p.rate = v.rate;
      if (p.fresh) {
        p.fresh = false;
        startLag = Math.max(0, Math.min(0.4, startLag + error * 0.5));
      }
      if (Math.abs(error) > 0.5) {
        seek(p.el, expected + 0.05 * v.rate); // seeking takes a moment
        p.el.playbackRate = v.rate;
      } else {
        // Catch up (or wait) over about two seconds: by up to 10% when well
        // off, 5% when close (smaller changes are less visible).
        const most = Math.abs(error) > 0.1 ? 0.1 : 0.05;
        const nudge = Math.max(-most, Math.min(most, error / 2));
        p.el.playbackRate = v.rate * (1 + nudge);
      }
    }
    return;
  }
  const p = pictures.get(m.cue);
  if (!p) return;
  const el = p.el;
  switch (m.type) {
    case "show":
      // Its look is in force from `at`; what it looked like before doesn't
      // drift into it.
      addKey(p, { at: m.at, look: m.look, jump: true });
      when(p, m.at, (late) => {
        p.fade = null;
        el.style.zIndex = String(p.picture.layer * 100000 + (m.order % 100000));
        draw(p, clock());
        el.style.visibility = "visible";
        p.fresh = el instanceof HTMLVideoElement;
        play(p, m.position + (late + startLag) * m.rate, m.rate);
      });
      break;
    case "look":
      addKey(p, { at: m.at, look: m.look });
      break;
    case "pause":
      when(p, m.at, () => {
        p.playing = false;
        if (el instanceof HTMLVideoElement) {
          el.pause();
          seek(el, m.position);
        }
      });
      break;
    case "resume":
      when(p, m.at, (late) => play(p, m.position + (late + startLag) * m.rate, m.rate));
      break;
    case "fade_out":
      when(p, m.at, () => {
        p.fade = { at: m.at, duration: m.duration };
      });
      break;
    case "hide":
      when(p, m.at, () => {
        p.playing = false;
        p.fade = null;
        el.style.visibility = "hidden";
        if (el instanceof HTMLVideoElement) {
          el.pause();
          seek(el, p.picture.start);
        }
      });
      break;
  }
}

function receive(batch: Batch) {
  heard(batch.now);
  for (const m of batch.messages) apply(m);
}

async function main() {
  if (await win.isFullscreen().catch(() => false)) document.body.style.cursor = "none";
  else document.body.style.cursor = "default";
  // Listen first, then catch up: batches that come meanwhile wait their turn.
  let waiting: Batch[] | null = [];
  await listen<Batch>("video", (e) => {
    if (waiting) waiting.push(e.payload);
    else receive(e.payload);
  });
  const hello = await invoke<Batch>("video_hello");
  receive(hello);
  for (const b of waiting) if (b.now >= hello.now) receive(b);
  waiting = null;
}

// No reloading (F5 / Ctrl+R) mid-show: the picture would drop out while it catches up.
window.addEventListener(
  "keydown",
  (e) => {
    if (e.key === "F5" || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "r")) e.preventDefault();
  },
  true,
);

void main();
