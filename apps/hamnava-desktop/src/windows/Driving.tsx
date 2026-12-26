import { useEffect, useState, type JSX } from "react";
import { listen } from "@tauri-apps/api/event";
import "../driving/driving.css";

export type Status = "listening" | "thinking" | "working";
type Payload = [Status, string | null] | null;
/** bead: the point it grows from · open: stretched to the status width · fold: collapsing back to a point and gone. */
type Phase = "bead" | "open" | "fold";

const LABEL: Record<Status, string> = {
  listening: "Listening",
  thinking: "Thinking",
  working: "Hamnava is driving",
};

/** The frosted glass notch hanging from the top edge (design/DESIGN-SYSTEM.md):
 * STRETCH from a point when you ask, WIDEN while the agent drives, FOLD back to
 * a point and vanish when done. Its underglow tells who has the mouse. Rust
 * places and shows the window, and hides it once FOLD has played. */
export function Driving(): JSX.Element | null {
  const [status, setStatus] = useState<[Status, string | null] | null>(null);
  const [phase, setPhase] = useState<Phase>("fold");
  useEffect(() => {
    document.documentElement.classList.add("driving-window");
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listen<Payload>("status", ({ payload }) => {
      if (payload) {
        setStatus(payload);
        // Start from the bead, then stretch on the next frame so the width transitions.
        setPhase((current) => (current === "open" ? "open" : "bead"));
        requestAnimationFrame(() => requestAnimationFrame(() => setPhase("open")));
      } else setPhase("fold");
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
      document.documentElement.classList.remove("driving-window");
    };
  }, []);

  if (!status) return null;
  const [kind, stop] = status;
  return (
    <>
      <div
        className="notch"
        data-status={kind}
        data-phase={phase}
        role={kind === "working" ? "alert" : "status"}
      >
        <span className="notch-dot" aria-hidden="true" />
        <span className="notch-label">
          {LABEL[kind]}
          {kind === "working" && (stop ? <> · <kbd>{stop}</kbd> takes it back</> : <> · ■ in chat stops it</>)}
        </span>
      </div>
      {/* After the notch, so the notch keeps its element and its widths ease. */}
      {kind === "working" && phase === "open" && <div className="driving-vignette" aria-hidden="true" />}
    </>
  );
}
