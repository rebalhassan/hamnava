import { useCallback, useEffect, useRef, useState, type JSX } from "react";
import { listen } from "@tauri-apps/api/event";
import { stageClose, stageHush, stageListen, stageReady, stageStepBack, type HumReading } from "../bridge/stageCommands";
import { HumTracker, toTune, TUNE_LENGTH } from "../stage/hum";
import { petArea, tuneLine, type Area } from "../stage/line";
import { BEAT_MS, hum, playTune } from "../stage/sound";
import { harmony, markDuetPlayed, saveTune, SCALE } from "../stage/tune";
import "../stage/stage.css";

/** The pet's half of the duet, as places in SCALE. */
const CALL = [0, 2, 3];
/** The pet flies in over the desktop (stage.css has the same time). */
const ARRIVAL_MS = 3400;
const HELLO_MS = 1100;
const LINE_MS = 3000;
/** Focus that stays away this long has really gone to another app. */
const SETTLE_MS = 300;

type Phase = "arriving" | "calling" | "answering" | "ours" | "pointing";
type Hearing = "waiting" | "listening" | "deaf" | "stopped";

const stillness = (): boolean => window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches ?? false;
const close = (left = false): void => void stageClose(left).catch(() => console.warn("Could not close the welcome."));

/** Act 1 of the welcome: the pet arrives, hums, and sings back whatever it hears. */
export function Stage(): JSX.Element {
  const [phase, setPhase] = useState<Phase>("arriving");
  const [hearing, setHearing] = useState<Hearing>("waiting");
  const [clock, setClock] = useState<Area | null>(null);
  const [lit, setLit] = useState<number | null>(null);
  const [sung, setSung] = useState(0);
  const [line, setLine] = useState("");
  const root = useRef<HTMLDivElement>(null);
  const clockRef = useRef<Area | null>(null);
  const clicked = useRef<number[]>([]);
  const answered = useRef(false);
  const timers = useRef<number[]>([]);
  const later = useCallback((work: () => void, ms: number): void => {
    timers.current.push(window.setTimeout(work, ms));
  }, []);

  /** The tune is complete: sing it together and draw it over the desktop. */
  const sing = useCallback((notes: number[]): void => {
    if (answered.current) return;
    answered.current = true;
    void stageHush().catch(() => undefined);
    saveTune(notes);
    later(() => {
      const screen = { width: window.innerWidth, height: window.innerHeight };
      setLine(tuneLine(notes, clockRef.current ?? petArea(screen), screen));
      setPhase("ours");
      playTune(notes, { harmonised: true });
      later(() => setPhase("pointing"), stillness() ? 1500 : LINE_MS);
    }, 600);
  }, [later]);

  useEffect(() => {
    document.documentElement.classList.add("stage-window");
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const keep = (stop: () => void): void => (disposed ? stop() : void unlisteners.push(stop));
    const tracker = new HumTracker();
    const started = performance.now();

    const begin = async (): Promise<void> => {
      keep(await listen<HumReading>("hum", ({ payload }) => {
        if (answered.current || clicked.current.length > 0) return;
        const now = performance.now() - started;
        root.current?.style.setProperty("--level", String(Math.min(1, payload.level * 8)));
        tracker.push(payload.hz, now);
        setSung(Math.min(TUNE_LENGTH, tracker.notes.length));
        if (tracker.done(now)) sing(toTune(tracker.notes));
      }));
      keep(await listen<boolean>("hum-ended", ({ payload: worked }) => {
        // A tune cut short by the time limit still counts.
        if (!answered.current && clicked.current.length === 0 && tracker.notes.length > 0) sing(toTune(tracker.notes));
        else setHearing(worked ? "stopped" : "deaf");
      }));
      if (disposed) return;
      const scene = await stageReady();
      if (disposed) return;
      markDuetPlayed();
      clockRef.current = scene.clock;
      setClock(scene.clock);
      // Someone is busy in another app, and the system kept them there.
      later(() => { if (!document.hasFocus()) void stageStepBack().catch(() => undefined); }, SETTLE_MS);
      const arrival = (stillness() ? 0 : ARRIVAL_MS) + HELLO_MS;
      later(() => setPhase("calling"), arrival);
      CALL.forEach((place, index) => {
        later(() => { setLit(place); hum(SCALE[place]); }, arrival + 500 + index * BEAT_MS);
      });
      later(() => {
        setLit(null);
        setPhase("answering");
        if (clicked.current.length > 0) return;
        // What they are saying is meant for another window.
        if (!document.hasFocus()) {
          setHearing("stopped");
          return;
        }
        setHearing("listening");
        void stageListen().catch(() => setHearing("deaf"));
      }, arrival + 500 + CALL.length * BEAT_MS + 200);
    };
    void begin().catch(() => close());

    return () => {
      disposed = true;
      timers.current.forEach(clearTimeout);
      timers.current = [];
      unlisteners.forEach((stop) => stop());
      document.documentElement.classList.remove("stage-window");
    };
  }, [later, sing]);

  // Switching to another app is leaving: a stage over everything must not argue.
  const asksForMicrophone = hearing === "listening" && navigator.userAgent.includes("Mac");
  useEffect(() => {
    let timer: number | undefined;
    const onBlur = (): void => {
      // macOS takes the focus to ask about the microphone.
      if (asksForMicrophone) return;
      clearTimeout(timer);
      timer = window.setTimeout(() => { if (!document.hasFocus()) close(true); }, SETTLE_MS);
    };
    window.addEventListener("blur", onBlur);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("blur", onBlur);
    };
  }, [asksForMicrophone]);

  const click = useCallback((place: number): void => {
    if (answered.current || clicked.current.length >= TUNE_LENGTH) return;
    // The microphone would hear the notes being clicked.
    if (clicked.current.length === 0) void stageHush().catch(() => undefined);
    const note = SCALE[place];
    clicked.current.push(note);
    setHearing("stopped");
    setSung(clicked.current.length);
    setLit(place);
    later(() => setLit(null), 300);
    hum(note);
    hum(harmony(note, clicked.current[0]), { delayMs: 90, gain: 0.08 });
    if (clicked.current.length === TUNE_LENGTH) sing([...clicked.current]);
  }, [later, sing]);

  const playable = phase === "calling" || phase === "answering";
  useEffect(() => {
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === "Escape") close();
      else if (playable && !event.repeat && /^[1-5]$/.test(event.key)) click(Number(event.key) - 1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [playable, click]);

  const pose = phase === "answering" && hearing === "listening" ? "listening" : phase === "arriving" ? "idle" : "speaking";
  const [title, hint] = captions(phase, hearing, clock !== null);

  return (
    <div ref={root} className="stage" data-phase={phase}>
      <div className="stage-dim" />
      {line && (
        <svg className="stage-line" aria-hidden="true">
          <path d={line} pathLength={1} />
        </svg>
      )}
      <div className="stage-pet" data-pose={pose} />
      <div className="stage-words" role="status">
        <p>{title}</p>
        {hint && <small>{hint}</small>}
      </div>
      {playable && (
        <div className="stage-play">
          <div className="stage-notes" role="group" aria-label="Notes">
            {SCALE.map((note, place) => (
              <button key={note} type="button" aria-label={`Note ${place + 1}`} data-lit={lit === place} onClick={() => click(place)}>
                {place + 1}
              </button>
            ))}
          </div>
          <div className="stage-count" role="img" aria-label={`${sung} of ${TUNE_LENGTH} notes`}>
            {Array.from({ length: TUNE_LENGTH }, (_, index) => <i key={index} data-on={index < sung} />)}
          </div>
        </div>
      )}
      {phase === "pointing" && (
        <button type="button" className="stage-next" autoFocus onClick={() => close()}>Help Hamnava get set up</button>
      )}
      {phase !== "pointing" && <button type="button" className="stage-skip" onClick={() => close()}>Skip to setup</button>}
    </div>
  );
}

/** The pet's line, and a quieter one under it. */
function captions(phase: Phase, hearing: Hearing, clock: boolean): [string, string?] {
  switch (phase) {
    case "arriving": return [""];
    case "calling": return ["Hum this back to me."];
    case "answering":
      if (hearing === "deaf") return ["I can't hear your microphone.", "Click 3 notes instead."];
      if (hearing === "stopped") return ["Your turn.", "Click any 3 notes."];
      return ["Hum this back to me.", "Any tune will do. Or click 3 notes."];
    case "ours": return ["That's ours now."];
    case "pointing": return [clock ? "I can point at things, too." : "Nice to meet you.", "You'll hear our tune when I start up."];
  }
}
