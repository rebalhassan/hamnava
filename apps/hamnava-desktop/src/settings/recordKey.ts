/** Turns keyboard events into the canonical hotkey string the Rust
 * `Accelerator` parser accepts (`Ctrl+Alt+Shift+Super+Key`). Uses
 * `KeyboardEvent.code`, so the hotkey is the physical key on any layout. */

export interface KeyPress {
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

export type RecordResult =
  | { kind: "pending"; preview: string }
  | { kind: "done"; accelerator: string }
  | { kind: "cancel" }
  | { kind: "invalid"; preview: string; reason: string };

const MODIFIER_CODES = new Set([
  "ControlLeft",
  "ControlRight",
  "AltLeft",
  "AltRight",
  "ShiftLeft",
  "ShiftRight",
  "MetaLeft",
  "MetaRight",
  "OSLeft",
  "OSRight",
]);

const NAMED: Record<string, string> = {
  Space: "Space",
  Enter: "Enter",
  NumpadEnter: "Enter",
  Tab: "Tab",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
};

export function keyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  return NAMED[code] ?? null;
}

function modifiers(p: KeyPress): string[] {
  const out: string[] = [];
  if (p.ctrlKey) out.push("Ctrl");
  if (p.altKey) out.push("Alt");
  if (p.shiftKey) out.push("Shift");
  if (p.metaKey) out.push("Super");
  return out;
}

/** Finish the Windows-only Alt+Super chord on release, so Alt+Super+K
 * can still be recorded normally on keydown. */
export function recordModifierRelease(p: KeyPress): RecordResult | null {
  if (p.ctrlKey || p.shiftKey) return null;
  const altReleased = p.code === "AltLeft" || p.code === "AltRight";
  const superReleased = ["MetaLeft", "MetaRight", "OSLeft", "OSRight"].includes(p.code);
  if ((altReleased && p.metaKey) || (superReleased && p.altKey)) {
    return { kind: "done", accelerator: "Alt+Super" };
  }
  return null;
}

export function recordKey(p: KeyPress): RecordResult {
  const mods = modifiers(p);
  if (p.code === "Escape" && mods.length === 0) return { kind: "cancel" };
  if (MODIFIER_CODES.has(p.code)) return { kind: "pending", preview: [...mods, "…"].join("+") };
  const key = keyName(p.code);
  if (key === null) {
    return { kind: "invalid", preview: mods.join("+"), reason: "That key can't be used in a hotkey." };
  }
  const accelerator = [...mods, key].join("+");
  return { kind: "done", accelerator };
}
