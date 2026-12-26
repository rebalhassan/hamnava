// Renders asset cards to PNGs in headless Chrome, for a human (or a reviewing agent) to look at.
//   node scripts/gallery.mjs [domain|id ...] [--out DIR]
// With no names it renders every card. Each card's example is drawn, then each of its gallery variants
// (extreme parameters), with the asset's anchors marked in red. Writes <id>[-<n>].png and report.json to DIR
// (default: gallery-out/, git-ignored) and prints each render's errors and the kit's layout notes.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "vite";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const args = process.argv.slice(2);
const outAt = args.indexOf("--out");
const out = resolve(outAt >= 0 ? args[outAt + 1] : join(root, "gallery-out"));
const names = args.filter((a, i) => !(outAt >= 0 && (i === outAt || i === outAt + 1)));
const chrome = process.env.CHROME_BIN
  || (process.platform === "win32" ? "C:/Program Files/Google/Chrome/Application/chrome.exe" : "google-chrome");

const directory = mkdtempSync(join(tmpdir(), "hamnava-gallery-"));
try {
  const entry = join(directory, "entry.js");
  const canvas = join(root, "src/canvas");
  writeFileSync(entry, `
    import { Kit } from ${JSON.stringify(join(canvas, "kit.ts"))};
    import { assetKitApi } from ${JSON.stringify(join(canvas, "assets/api.ts"))};
    import { camel } from ${JSON.stringify(join(canvas, "assets/card.ts"))};
    import { ASSETS_2D, CARDS } from ${JSON.stringify(join(canvas, "assets/registry.ts"))};
    import { runChunk } from ${JSON.stringify(join(canvas, "chunk.ts"))};
    const names = ${JSON.stringify(names)};
    const measurer = document.createElement("canvas").getContext("2d");
    const measure = (text, font) => { measurer.font = font; return measurer.measureText(text).width; };
    const variants = new Map(ASSETS_2D.map((a) => [a.card.id, a.gallery ?? []]));
    const picked = CARDS.filter((c) => c.mode === "2d" && (names.length === 0 || names.includes(c.id) || names.includes(c.domain)));
    const shots = [];
    for (const card of picked) {
      [card.example, ...(variants.get(card.id) ?? [])].forEach((code, n) => {
        const kit = new Kit(measure);
        let error = null;
        try { error = runChunk(code, { kit: assetKitApi(kit) }); } catch (e) { error = String(e); }
        const c = document.createElement("canvas");
        c.width = 1280; c.height = 720;
        const g = c.getContext("2d");
        kit.render(g, Math.max(0, ...kit.mark().items.map((i) => i.start + i.dur)) + 0.05);
        const items = kit.mark().items;
        const own = items.find((i) => i.kind === camel(card.id)) ?? items[0];
        const anchors = own?.built?.anchors ?? {};
        g.font = "600 13px Arial";
        for (const [name, [x, y]] of Object.entries(anchors)) {
          g.fillStyle = "rgba(220,30,30,0.9)";
          g.beginPath(); g.arc(x, y, 4, 0, Math.PI * 2); g.fill();
          g.fillText(name, x + 6, y - 6);
        }
        shots.push({ id: card.id, n, code, error, notes: kit.check(), anchors: Object.keys(anchors), png: c.toDataURL("image/png") });
      });
    }
    document.getElementById("result").textContent = JSON.stringify(shots);
  `);
  const bundle = await build({
    configFile: false, root, logLevel: "silent",
    build: { write: false, minify: false, rollupOptions: { input: entry, output: { format: "iife" } } },
  });
  const chunk = bundle.output.find((o) => o.type === "chunk");
  const file = join(directory, "gallery.html");
  writeFileSync(file, `<!doctype html><html><head><meta charset="utf-8"></head><body><pre id="result"></pre>
    <script>${chunk.code.replaceAll("</script", "<\\/script")}</script></body></html>`);
  const browser = spawnSync(chrome, [
    "--headless", "--no-sandbox", "--disable-gpu", `--user-data-dir=${join(directory, "profile")}`,
    "--virtual-time-budget=5000", "--dump-dom", pathToFileURL(file).href,
  ], { encoding: "utf8", timeout: 120_000, maxBuffer: 512 * 1024 * 1024 });
  if (browser.status !== 0) throw new Error(browser.error?.message || browser.stderr);
  const match = browser.stdout.match(/<pre id="result">([^<]*)<\/pre>/);
  if (!match || !match[1]) throw new Error("the gallery page returned nothing: " + browser.stderr.slice(0, 2000));
  const shots = JSON.parse(match[1].replaceAll("&amp;", "&").replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&quot;", '"'));
  mkdirSync(out, { recursive: true });
  for (const s of shots) {
    const name = `${s.id}${s.n ? `-${s.n}` : ""}.png`;
    writeFileSync(join(out, name), Buffer.from(s.png.split(",")[1], "base64"));
    delete s.png;
    s.file = join(out, name);
    const flag = s.error ? "ERROR" : s.notes.length ? "NOTES" : "ok";
    console.log(`${flag.padEnd(5)} ${name}${s.error ? `  ${s.error}` : ""}${s.notes.length ? `  ${s.notes.join(" | ")}` : ""}`);
  }
  writeFileSync(join(out, "report.json"), JSON.stringify(shots, null, 2));
  console.log(`${shots.length} renders in ${out}`);
} finally {
  rmSync(directory, { recursive: true, force: true });
}
