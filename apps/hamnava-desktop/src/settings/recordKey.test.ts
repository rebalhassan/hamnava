import { describe, expect, it } from "vitest";
import { keyName, recordKey, recordModifierRelease, type KeyPress } from "./recordKey";

const press = (code: string, mods: Partial<KeyPress> = {}): KeyPress => ({
  code,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
});

describe("keyName", () => {
  it("maps physical codes to canonical names", () => {
    expect(keyName("KeyK")).toBe("K");
    expect(keyName("Digit7")).toBe("7");
    expect(keyName("F12")).toBe("F12");
    expect(keyName("ArrowLeft")).toBe("Left");
    expect(keyName("NumpadEnter")).toBe("Enter");
  });

  it("rejects keys the backends can't bind", () => {
    expect(keyName("CapsLock")).toBeNull();
    expect(keyName("Numpad5")).toBeNull();
    expect(keyName("IntlBackslash")).toBeNull();
    expect(keyName("F25")).toBeNull();
  });
});

describe("recordModifierRelease", () => {
  it("records Alt+Windows when either modifier is released, on either side", () => {
    for (const code of ["AltLeft", "AltRight"]) {
      expect(recordModifierRelease(press(code, { metaKey: true }))).toEqual({
        kind: "done", accelerator: "Alt+Super",
      });
    }
    for (const code of ["MetaLeft", "MetaRight"]) {
      expect(recordModifierRelease(press(code, { altKey: true }))).toEqual({
        kind: "done", accelerator: "Alt+Super",
      });
    }
  });

  it("ignores other combinations and non-modifier releases", () => {
    expect(recordModifierRelease(press("AltLeft"))).toBeNull();
    expect(recordModifierRelease(press("KeyK", { altKey: true, metaKey: true }))).toBeNull();
    expect(recordModifierRelease(press("MetaLeft", { altKey: true, ctrlKey: true }))).toBeNull();
    expect(recordModifierRelease(press("AltLeft", { metaKey: true, shiftKey: true }))).toBeNull();
  });
});

describe("recordKey", () => {
  it("accepts a modifier + key in canonical order", () => {
    expect(recordKey(press("Space", { shiftKey: true, ctrlKey: true }))).toEqual({
      kind: "done",
      accelerator: "Ctrl+Shift+Space",
    });
    expect(recordKey(press("KeyK", { metaKey: true, altKey: true }))).toEqual({
      kind: "done",
      accelerator: "Alt+Super+K",
    });
  });

  it("previews while only modifiers are held", () => {
    expect(recordKey(press("ShiftLeft", { shiftKey: true, ctrlKey: true }))).toEqual({
      kind: "pending",
      preview: "Ctrl+Shift+…",
    });
  });

  it("cancels on a bare Escape", () => {
    expect(recordKey(press("Escape"))).toEqual({ kind: "cancel" });
  });

  it("treats Ctrl+Escape as an unsupported key, not a cancel", () => {
    expect(recordKey(press("Escape", { ctrlKey: true })).kind).toBe("invalid");
  });

  it("accepts a bare letter or Shift+letter", () => {
    expect(recordKey(press("KeyA")).kind).toBe("done");
    expect(recordKey(press("KeyA", { shiftKey: true })).kind).toBe("done");
  });

  it("allows a lone function key", () => {
    expect(recordKey(press("F9"))).toEqual({ kind: "done", accelerator: "F9" });
  });

  it("rejects unsupported keys with a reason", () => {
    const result = recordKey(press("CapsLock", { ctrlKey: true }));
    expect(result.kind).toBe("invalid");
  });
});
