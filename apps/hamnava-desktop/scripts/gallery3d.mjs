// Renders 3D asset cards to PNGs in headless Chrome (WebGL through SwiftShader), for a human or a reviewing agent.
//   node scripts/gallery3d.mjs [domain|id ...] [--out DIR] [--modes]
// With no names it renders every 3D card. Each card's example is drawn, then each gallery variant, after
// two simulated seconds of motion. --modes also renders each example exploded, x-rayed and cut away.
// Writes <id>[-<n>|-<mode>].png and report.json to DIR (default: gallery-out/3d/, git-ignored).
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "vite";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const args = process.argv.slice(2);
const outAt = args.indexOf("--out");
const out = resolve(outAt >= 0 ? args[outAt + 1] : join(root, "gallery-out", "3d"));
const modes = args.includes("--modes");
const names = args.filter((a, i) => a !== "--modes" && !(outAt >= 0 && (i === outAt || i === outAt + 1)));
const chrome = process.env.CHROME_BIN
  || (process.platform === "win32" ? "C:/Program Files/Google/Chrome/Application/chrome.exe" : "google-chrome");

const directory = mkdtempSync(join(tmpdir(), "hamnava-gallery3d-"));
try {
  const entry = join(directory, "entry.js");
  const canvas = join(root, "src/canvas");
  writeFileSync(entry, `
    import * as THREE from "three";
    import { Kit3D } from ${JSON.stringify(join(canvas, "kit3d/kit3d.ts"))};
    import { assetKit3dApi } from ${JSON.stringify(join(canvas, "assets/api3d.ts"))};
    import { ASSETS_3D, CARDS_3D } from ${JSON.stringify(join(canvas, "assets/registry3d.ts"))};
    import { runChunk } from ${JSON.stringify(join(canvas, "chunk.ts"))};
    const names = ${JSON.stringify(names)};
    const withModes = ${JSON.stringify(modes)};
    const variants = new Map(ASSETS_3D.map((a) => [a.card.id, a.gallery ?? []]));
    const picked = CARDS_3D.filter((c) => names.length === 0 || names.includes(c.id) || names.includes(c.domain));
    const el = document.createElement("canvas");
    el.width = 960; el.height = 540;
    const renderer = new THREE.WebGLRenderer({ canvas: el, antialias: true, preserveDrawingBuffer: true });
    renderer.setSize(960, 540, false);
    const shots = [];
    const shoot = (card, n, code, mode) => {
      const scene = new THREE.Scene();
      scene.background = new THREE.Color("#1b1f24");
      const camera = new THREE.PerspectiveCamera(45, 960 / 540, 0.05, 200);
      camera.position.set(4, 3, 6); camera.lookAt(0, 0, 0);
      scene.add(new THREE.HemisphereLight(0xffffff, 0x334455, 1.2));
      const sun = new THREE.DirectionalLight(0xffffff, 2); sun.position.set(5, 8, 6); scene.add(sun);
      const params = {};
      const kit = new Kit3D({ scene, camera, renderer, params: () => params });
      let error = null;
      const param = (name, min, max, value) => { params[name] = value ?? min ?? 0; return params[name]; };
      try {
        error = runChunk(code, { kit3d: assetKit3dApi(kit), THREE, scene, camera, param, params, onFrame: () => undefined, state: {} });
        if (!error && mode) runChunk("kit3d." + mode, { kit3d: assetKit3dApi(kit) });
        kit.fit();
        for (let i = 0; i <= 240; i++) kit.update(i / 120, 1 / 120);
      } catch (e) { error = String(e && e.stack || e); }
      try { renderer.render(scene, camera); } catch (e) { error = error || String(e); }
      // labels on screen, in pixels, and any two that overlap
      const P11 = camera.projectionMatrix.elements[5], rects = [];
      scene.traverse((s) => {
        if (!(s instanceof THREE.Sprite)) return;
        const p = s.getWorldPosition(new THREE.Vector3()).project(camera);
        const w = (s.scale.x * P11 * 540) / 2, h = (s.scale.y * P11 * 540) / 2;
        const x0 = ((p.x + 1) * 960) / 2 - s.center.x * w, y0 = ((1 - p.y) * 540) / 2 - h / 2;
        rects.push([Math.round(x0), Math.round(y0), Math.round(w), Math.round(h)]);
      });
      const overlaps = [];
      rects.forEach((a, i) => rects.slice(i + 1).forEach((b, j) => {
        if (Math.min(a[0] + a[2], b[0] + b[2]) - Math.max(a[0], b[0]) > 1 && Math.min(a[1] + a[3], b[1] + b[3]) - Math.max(a[1], b[1]) > 1) overlaps.push([i, i + 1 + j, a, b]);
      }));
      if (overlaps.length) error = error || "labels overlap: " + JSON.stringify(overlaps);
      const gl = renderer.getContext();
      const glError = gl.getError();
      shots.push({ id: card.id, n, mode: mode ? mode.replace(/\\(.*/, "") : null, code, error: error || (glError ? "webgl error " + glError : null), parts: kit.size, png: el.toDataURL("image/png") });
    };
    for (const card of picked) {
      [card.example, ...(variants.get(card.id) ?? [])].forEach((code, n) => shoot(card, n, code, null));
      if (withModes) for (const mode of ["explode(1)", "xray(1)", "cutaway({a: [0, 0, 1]})"]) shoot(card, 0, card.example, mode);
    }
    document.getElementById("result").textContent = JSON.stringify(shots);
  `);
  const bundle = await build({
    configFile: false, root, logLevel: "silent",
    // the entry sits in a temp folder, so point bare "three" at this app's copy (the one kit3d imports)
    resolve: { alias: [{ find: /^three$/, replacement: join(root, "node_modules/three/build/three.module.js") }] },
    build: { write: false, minify: false, rollupOptions: { input: entry, output: { format: "iife", inlineDynamicImports: true } } },
  });
  const chunk = bundle.output.find((o) => o.type === "chunk");
  const file = join(directory, "gallery.html");
  writeFileSync(file, `<!doctype html><html><head><meta charset="utf-8"></head><body><pre id="result"></pre>
    <script>window.onerror = (m) => { document.getElementById("result").textContent = JSON.stringify([{ id: "page", n: 0, error: String(m), png: "," }]); };</script>
    <script>${chunk.code.replaceAll("</script", "<\\/script")}</script></body></html>`);
  const browser = spawnSync(chrome, [
    "--headless", "--no-sandbox", "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist",
    `--user-data-dir=${join(directory, "profile")}`, "--virtual-time-budget=60000", "--dump-dom", pathToFileURL(file).href,
  ], { encoding: "utf8", timeout: 600_000, maxBuffer: 1024 * 1024 * 1024 });
  if (browser.status !== 0) throw new Error(browser.error?.message || browser.stderr);
  const match = browser.stdout.match(/<pre id="result">([^<]*)<\/pre>/);
  if (!match || !match[1]) throw new Error("the gallery page returned nothing: " + browser.stderr.slice(0, 2000));
  const shots = JSON.parse(match[1].replaceAll("&amp;", "&").replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&quot;", '"'));
  mkdirSync(out, { recursive: true });
  for (const s of shots) {
    const name = `${s.id}${s.n ? `-${s.n}` : ""}${s.mode ? `-${s.mode}` : ""}.png`;
    if (s.png && s.png.length > 1) writeFileSync(join(out, name), Buffer.from(s.png.split(",")[1], "base64"));
    delete s.png;
    s.file = join(out, name);
    console.log(`${(s.error ? "ERROR" : "ok").padEnd(5)} ${name}${s.error ? `  ${s.error.split("\n")[0]}` : ""}`);
  }
  writeFileSync(join(out, "report.json"), JSON.stringify(shots, null, 2));
  console.log(`${shots.length} renders in ${out}`);
} finally {
  rmSync(directory, { recursive: true, force: true });
}
