// Show → Remote control (OSC): let a controller on the network (Companion,
// TouchOSC, a lighting desk, another computer's QLab) run the show by OSC
// messages, with QLab's addresses. Kept on this computer, not in the show.

import { useState } from "react";
import type { OscSettings, OscStatus } from "./api";

export const OSC_DEFAULTS: OscSettings = { enabled: false, port: 53000, passcode: "" };

const ADDRESSES: [string, string][] = [
  ["/go", "GO on the list shown"],
  ["/stop  or  /panic", "Stop all (fading out where cues fade); twice: at once"],
  ["/hardStop", "Stop everything at once"],
  ["/pause  /resume", "Pause or resume every running cue"],
  ["/playhead/next  /playhead/previous", "Stand by the cue below or above"],
  ["/select/{number}", "Stand a cue by"],
  ["/cue/{number}/start", "Start a cue (also stop, pause, resume)"],
  ["/cue/{number}/name", "Ask a cue's name (also number, type, uniqueID, isRunning)"],
  ["/cue/playhead/name", "Ask the standby cue's name"],
  ["/runningCues", "Ask which cues are running"],
  ["/connect {passcode}", "Give the passcode (once, from each controller)"],
];

export function OscDialog({
  settings,
  status,
  onApply,
  onClose,
}: {
  settings: OscSettings;
  status: OscStatus | null;
  onApply: (settings: OscSettings) => void;
  onClose: () => void;
}) {
  const [enabled, setEnabled] = useState(settings.enabled);
  const [port, setPort] = useState(String(settings.port));
  const [passcode, setPasscode] = useState(settings.passcode);
  const portNumber = Number(port.trim());
  const portOk = Number.isInteger(portNumber) && portNumber >= 1024 && portNumber <= 65535;
  const draft: OscSettings = { enabled, port: portOk ? portNumber : settings.port, passcode: passcode.trim() };
  const changed =
    draft.enabled !== settings.enabled || draft.port !== settings.port || draft.passcode !== settings.passcode;

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="dialog shortcuts osc" role="dialog" aria-labelledby="osc-title">
        <h2 id="osc-title">Remote control (OSC)</h2>
        <p className="muted small">
          Run the show from a controller on the network, by OSC messages sent over UDP. The addresses are QLab's, so a
          controller set up for QLab mostly works as it is. Remote control runs the show; it doesn't edit it. Kept on
          this computer.
        </p>
        <div className="setup-form">
          <label className="check">
            <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
            <span>Listen for remote control</span>
          </label>
          <label>
            <span>Port</span>
            <input
              type="text"
              aria-label="Port"
              value={port}
              onChange={(e) => setPort(e.target.value)}
              className={portOk ? undefined : "invalid"}
            />
          </label>
          <label>
            <span>Passcode</span>
            <input
              type="text"
              aria-label="Passcode"
              value={passcode}
              placeholder="none: anyone on the network"
              onChange={(e) => setPasscode(e.target.value)}
            />
          </label>
          {!portOk && <p className="problem small">The port is a number from 1024 to 65535 (QLab's is 53000).</p>}
          <p className="muted small">
            With a passcode, a controller sends /connect and the passcode first; until then the player answers its
            commands "denied". Without one, anyone on the network can run the show.
          </p>
        </div>
        <p className={status?.error ? "problem small" : "small"} aria-live="polite">
          {status?.error
            ? status.error
            : status?.listening
              ? `Listening on port ${status.port}${status.address ? ` at ${status.address}` : ""}. Replies go back to the sender, as /reply/… with JSON.`
              : "Not listening."}
        </p>
        <div className="shortcut-group">
          <h3>Addresses</h3>
          <p className="muted small">
            A cue is named by its number. /workspace/{"{id}"}/ in front is allowed. GO and standby moves act on the
            list shown in the window.
          </p>
          <table>
            <tbody>
              {ADDRESSES.map(([address, what]) => (
                <tr key={address}>
                  <th>
                    {address.split(/\s{2}/).map((a, i) =>
                      a === "or" ? (
                        <span key={i} className="muted">
                          {" or "}
                        </span>
                      ) : (
                        <kbd key={i}>{a}</kbd>
                      ),
                    )}
                  </th>
                  <td>{what}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <div className="dialog-buttons">
          <button onClick={onClose}>Close</button>
          <button className="primary" disabled={!portOk || !changed} onClick={() => onApply(draft)}>
            Apply
          </button>
        </div>
      </section>
    </div>
  );
}
