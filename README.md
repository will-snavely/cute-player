# cute-player

Runs [cute](https://github.com/will-snavely/cute) cue lists live: load a
show file, press GO.

**Status: early.** The cue engine runs every behavior in cute's
[RUNTIME.md](https://github.com/will-snavely/cute/blob/main/RUNTIME.md) and
passes all of cute's conformance cases. It doesn't play sound yet; audio
output is next.

## Goals

- **Stable.** A show must not stop because of the player. The engine runs
  apart from any UI, never touches the network during a show, and checks
  everything it can before the first GO.
- **Runs anywhere.** Windows, macOS and Linux first; phones and tablets
  later, starting as remote controls.
- **Fits the hardware it's given.** A show names logical outputs; each
  machine maps them to its own devices, and the player reports anything
  missing before the show instead of failing in it.

## Layout

| Path | What |
|---|---|
| `crates/cute-engine` | Show loader and cue engine. No audio, no UI: it decides what happens when, and how loud. |
| `crates/cute-player-cli` | The `cute-player` command. |
| `conformance/` | cute's conformance cases, copied from cute (`scripts/sync-conformance.sh`). |

Planned: an audio output crate (`cpal` for devices, `symphonia` for
decoding), then a Tauri desktop app, then MIDI/OSC/timecode triggers,
lighting (Art-Net, sACN, USB DMX) and video.

## Building

Needs Rust (via [rustup](https://rustup.rs)).

```sh
cargo test                     # unit tests and every conformance case
cargo run -p cute-player-cli -- check path/to/show.yaml
cargo run -p cute-player-cli -- conformance conformance
```

`check` loads a show and lists its media files, which are missing, and
which features this version doesn't play yet. Fetch media with cute first:
`cute media fetch show.yaml`.

On Linux, audio and the desktop app will also need system packages:

```sh
sudo apt install pkg-config libasound2-dev \
  libwebkit2gtk-4.1-dev libssl-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev
```

## How it relates to cute

cute (Python) defines the show format, validates it, exports to other
tools, and defines what running a show means (RUNTIME.md), with a
reference engine and conformance cases. This player implements the same
rules. When cute's spec changes, run `scripts/sync-conformance.sh` and
make the engine pass the new cases.

## License

MIT. See [LICENSE](LICENSE).
