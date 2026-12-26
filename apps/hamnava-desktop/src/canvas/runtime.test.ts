// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

interface Element { mode: "2d"; fresh: boolean; title: string; code: string; size?: "wide" | "large" | "square" | "tall" }
interface Runtime {
  __prepare(stage: { mode: "2d" | "3d"; title: string; size?: Element["size"] | null }): { error: string | null; notes: string[] };
  __canvas(element: Element): { error: string | null; notes: string[] };
  __look(): { title: string; width: number; height: number } | null;
}
const page = window as unknown as Runtime;
let frame: FrameRequestCallback;
let visible: string[];

beforeEach(async () => {
  vi.restoreAllMocks();
  vi.resetModules();
  document.body.innerHTML = '<div id="stage"></div><div id="params"></div>';
  document.title = "Canvas";
  visible = [];
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((fn) => { frame = fn; return 1; });
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue("data:image/jpeg;base64,AA==");
  const contexts = new WeakMap<HTMLCanvasElement, CanvasRenderingContext2D & { marks: string[] }>();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (this: HTMLCanvasElement) {
    const existing = contexts.get(this);
    if (existing) return existing;
    const marks: string[] = [];
    const context = {
      canvas: this, marks, fillStyle: "", scale() {}, save() {}, restore() {},
      beginPath() {}, moveTo() {}, lineTo() {}, stroke() { marks.push("stroke"); },
      translate() {}, rotate() {},
      fillText(text: string) { marks.push(text); },
      measureText(text: string) { return { width: text.length * 8 }; },
      fillRect(this: CanvasRenderingContext2D) { marks.push(String(this.fillStyle)); },
      drawImage(this: CanvasRenderingContext2D, source: HTMLCanvasElement) {
        if (this.canvas.parentElement?.id === "stage") visible = [...marks, ...(contexts.get(source)?.marks ?? [])];
      },
    } as unknown as CanvasRenderingContext2D & { marks: string[] };
    contexts.set(this, context);
    return context;
  });
  await import("./runtime");
});

const draw = (code: string, fresh = true, title = "Original") => page.__canvas({ mode: "2d", fresh, title, code });

describe("canvas size", () => {
  it.each([[undefined, 1280, 720], ["large", 1600, 900], ["square", 1080, 1080], ["tall", 810, 1440]] as const)(
    "uses the %s board's logical dimensions for code and snapshots",
    (size, width, height) => {
      const code = `if (width !== ${width} || height !== ${height}) throw Error('wrong coordinates');`;
      expect(page.__canvas({ mode: "2d", fresh: true, title: "Sized", code, size }).error).toBeNull();
      expect(page.__look()).toMatchObject({ width, height });
      expect(draw(code, false).error).toBeNull();
    },
  );
});

describe("a stage opened before its first part", () => {
  const open = (size?: Element["size"]) => page.__prepare({ mode: "2d", title: "Heat", size });
  const board = () => document.querySelector("#stage canvas");

  it("is the real board: its paper with the title on it, but not yet a drawing", () => {
    expect(open("large").error).toBeNull();
    frame(performance.now() + 100);
    expect(visible).toContain("#f4efe3");
    expect(visible).not.toContain("#ffffff");
    expect(document.body.style.background).toBe("rgb(244, 239, 227)");
    expect(document.title).toBe("Heat");
    expect(page.__look()).toBeNull();
  });

  it("keeps the same board when the first part arrives", () => {
    open("large");
    const before = board();
    expect(draw("if (width !== 1600) throw Error('size'); kit.caption('Chip')", true, "Heat").error).toBeNull();
    expect(board()).toBe(before);
    expect(page.__look()).toMatchObject({ title: "Heat", width: 1600, height: 900 });
  });

  it("gives way to a first part that asks for another size", () => {
    open("large");
    expect(page.__canvas({ mode: "2d", fresh: false, title: "First", code: "kit.title('Hi')", size: "tall" }).error).toBeNull();
    expect(document.querySelectorAll("#stage canvas")).toHaveLength(1);
    expect(page.__look()).toMatchObject({ title: "First", width: 810, height: 1440 });
  });

  it("waits again when the first part fails", () => {
    open("square");
    expect(draw("throw Error('bad')").error).toBe("bad");
    expect(page.__look()).toBeNull();
    expect(draw("if (width !== 1080) throw Error('size'); kit.title('Hi')").error).toBeNull();
    expect(page.__look()).not.toBeNull();
  });

  it("never covers a drawing that is already there", () => {
    draw("kit.title('Hi')");
    open();
    expect(page.__look()?.title).toBe("Original");
  });
});

describe("canvas replacement", () => {
  it("keeps the previous board if a replacement throws", () => {
    draw("ctx.fillStyle = 'red'; ctx.fillRect(0,0,10,10);");
    expect(draw("ctx.fillStyle = 'blue'; ctx.fillRect(0,0,10,10); throw Error('bad');", true, "Broken")).toMatchObject({ error: "bad" });
    expect(page.__look()?.title).toBe("Original");
    expect(visible).toContain("red");
    expect(visible).not.toContain("blue");
  });

  it("clears the replaced kit, ink, and queued strokes", () => {
    draw("kit.title('Old'); ctx.fillStyle = 'red'; ctx.fillRect(0,0,10,10); stroke([[0,0],[20,0]]);");
    draw("ctx.fillStyle = 'blue'; ctx.fillRect(0,0,10,10);");
    page.__look();
    expect(visible).toContain("blue");
    expect(visible).not.toContain("red");
    expect(visible).not.toContain("stroke");
    expect(visible.join("")).not.toContain("Old");
  });

  it("reports an earlier frame failure as a warning on a successful append", () => {
    draw("onFrame(() => { throw Error('old callback'); });");
    frame(performance.now());
    expect(draw("ctx.fillStyle = 'green'; ctx.fillRect(0,0,10,10);", false)).toEqual({
      error: null, notes: [expect.stringContaining("old callback")],
    });
    page.__look();
    expect(visible).toContain("green");
  });

  it("does not run strokes queued by a failing append", () => {
    draw("");
    draw("stroke([[0,0],[20,0]]); throw Error('bad');", false);
    page.__look();
    expect(visible).not.toContain("stroke");
  });
});
