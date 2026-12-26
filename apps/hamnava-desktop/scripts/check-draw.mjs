// Real Chromium SVG text metrics against the production Draw component.
// Only the native IPC boundary is replaced; no provider or Tauri runtime needed.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import { spawnSync } from "node:child_process";
import { build } from "vite";

const require = createRequire(import.meta.url);
const root = dirname(dirname(fileURLToPath(import.meta.url)));
const directory = mkdtempSync(join(tmpdir(), "hamnava-draw-"));
try {
  const eventMock = join(directory, "event.js");
  const coreMock = join(directory, "core.js");
  writeFileSync(eventMock, `export async function listen(name, handler) {
    if (name !== 'draw') throw new Error('Unexpected event: ' + name);
    window.sendDrawing = payload => handler({ payload });
    return () => { delete window.sendDrawing; };
  }`);
  writeFileSync(coreMock, `export async function invoke(name) {
    if (name === 'draw_ready') window.dispatchEvent(new Event('draw-ready'));
    else if (name !== 'draw_hide') throw new Error('Unexpected command: ' + name);
  }`);
  const entry = join(directory, "entry.js");
  writeFileSync(entry, `
    import React from ${JSON.stringify(require.resolve("react"))};
    import { createRoot } from ${JSON.stringify(require.resolve("react-dom/client"))};
    import { flushSync } from ${JSON.stringify(require.resolve("react-dom"))};
    import { Draw } from ${JSON.stringify(join(root, "src/windows/Draw.tsx"))};
    const result = { checked: 0, failures: [], reduced: matchMedia('(prefers-reduced-motion: reduce)').matches };
    window.addEventListener('draw-ready', () => {
      try {
        let generation = 0;
        for (const scale of [1, 2]) {
          for (const text of ['Click here', 'W'.repeat(80), '界'.repeat(80)]) {
            for (const [u, v] of [[0, 0], [10000, 0], [0, 10000], [10000, 10000]]) {
              flushSync(() => window.sendDrawing({
                generation: ++generation, width: 320, height: 200, scale, hold_ms: 10000,
                shapes: [{ kind: 'label', points: [[u, v]], text }],
              }));
              const label = document.querySelector('.draw-label');
              const bounds = label.getBoundingClientRect();
              const viewport = document.querySelector('svg').getBoundingClientRect();
              if (!(bounds.width > 0 && bounds.height > 0 &&
                bounds.left >= viewport.left - 0.1 && bounds.right <= viewport.right + 0.1 &&
                bounds.top >= viewport.top - 0.1 && bounds.bottom <= viewport.bottom + 0.1)) {
                result.failures.push({ scale, u, v, length: text.length, bounds: bounds.toJSON(), viewport: viewport.toJSON() });
              }
              if (result.reduced && getComputedStyle(label).animationName !== 'none') {
                result.failures.push('Reduced-motion label still animates');
              }
              result.checked++;
            }
          }
        }
        flushSync(() => window.sendDrawing({ generation: ++generation, width: 320, height: 200,
          scale: 1, hold_ms: 10000, shapes: [{ kind: 'arrow', points: [[0, 0], [10000, 10000]], text: '' }] }));
        if (result.reduced && getComputedStyle(document.querySelector('.draw-stroke')).animationName !== 'none') {
          result.failures.push('Reduced-motion stroke still animates');
        }
        const check = (ok, message) => { if (!ok) result.failures.push(message); };
        const sample = time => {
          for (const animation of document.getAnimations()) { animation.pause(); animation.currentTime = time; }
        };
        const matrix = selector => new DOMMatrix(getComputedStyle(document.querySelector(selector)).transform);
        flushSync(() => window.sendDrawing({ generation: ++generation, x: -1000, y: 0, width: 1000, height: 500,
          scale: 1, hold_ms: 3000, shapes: [
            { kind: 'box', points: [[1000, 1000], [4000, 4000]], text: '' },
            { kind: 'click', points: [[8000, 6000]], text: 'Save' },
          ] }));
        check(document.querySelectorAll('.draw-cursor').length === 1, 'Scene must have one assistant pointer');
        const ring = document.querySelector('.draw-click-ring');
        if (result.reduced) {
          for (const selector of ['.draw-pointer', '.draw-press', '.draw-box-grow', '.draw-click-ring']) {
            check(getComputedStyle(document.querySelector(selector)).animationName === 'none', selector + ' still animates with reduced motion');
          }
          check(Math.abs(matrix('.draw-pointer').e - 800) < 0.1, 'Reduced-motion pointer must be at the final target');
          check(Number(getComputedStyle(ring).opacity) > 0, 'Reduced-motion click needs a static indication');
        } else {
          sample(0);
          check(Number(getComputedStyle(ring).opacity) === 0, 'Click ripple is visible before arrival');
          check(Math.abs(matrix('.draw-box-grow').a) < 0.01, 'Box does not begin at its starting corner');
          sample(225);
          const boxScale = matrix('.draw-box-grow').a;
          const pointer = matrix('.draw-pointer');
          check(boxScale > 0 && boxScale < 1, 'Box does not expand during the drag');
          check(Math.abs(pointer.e - (100 + 300 * boxScale)) < 0.1 && Math.abs(pointer.f - (50 + 150 * boxScale)) < 0.1,
            'Pointer and expanding box are not synchronized');
          sample(450);
          check(Math.abs(matrix('.draw-pointer').e - 400) < 0.1, 'Box drag does not finish at its opposite corner');
          sample(970);
          check(Math.abs(matrix('.draw-pointer').e - 800) < 0.1, 'Pointer has not arrived before click');
          sample(1050);
          check(matrix('.draw-press').a < 0.9, 'Click press does not compress the pointer');
          check(Number(getComputedStyle(ring).opacity) === 0, 'Ripple must follow the press');
          sample(1180);
          check(Number(getComputedStyle(ring).opacity) > 0, 'Click ripple never appears after the press');
          sample(1450);
          check(Number(getComputedStyle(ring).opacity) === 0, 'Click ripple should finish, not repeat forever');
        }
        flushSync(() => window.sendDrawing({ generation: ++generation, x: -1000, y: 0, width: 1000, height: 500,
          scale: 1, hold_ms: 500, shapes: Array.from({ length: 12 }, (_, i) => i % 2
            ? { kind: 'click', points: [[8000, 6000]], text: '' }
            : { kind: 'box', points: [[1000, 1000], [4000, 4000]], text: '' }) }));
        for (const animation of document.getAnimations()) {
          check(animation.effect.getComputedTiming().endTime <= 500.01, 'Twelve-cue action exceeds the shortest hold');
        }
        flushSync(() => window.sendDrawing({ generation: ++generation, x: -1000, y: 0, width: 1000, height: 500,
          scale: 1, hold_ms: 1000, shapes: [{ kind: 'underline', points: [[1000, 5000], [9000, 5000], [1000, 6000], [4000, 6000]], text: '' }] }));
        const underline = document.querySelector('.draw-stroke');
        check(underline.getAttribute('d') === 'M100,250 L900,250 M100,300 L400,300', 'Wrapped underlines join separate lines');
        check(getComputedStyle(underline).strokeWidth === '3px', 'Primary strokes must be 3 CSS pixels');
        check(getComputedStyle(document.querySelector('.draw-halo')).strokeWidth === '6px', 'Contrast halos must be 6 CSS pixels');
        check(getComputedStyle(document.querySelector('svg')).pointerEvents === 'none', 'Overlay must stay click-through');
      } catch (error) { result.failures.push(String(error)); }
      document.getElementById('result').textContent = JSON.stringify(result);
    }, { once: true });
    flushSync(() => createRoot(document.getElementById('root')).render(React.createElement(Draw)));
  `);
  const bundle = await build({
    configFile: false,
    root,
    logLevel: "silent",
    esbuild: { jsx: "automatic" },
    resolve: { alias: [
      { find: "@tauri-apps/api/event", replacement: eventMock },
      { find: "@tauri-apps/api/core", replacement: coreMock },
    ] },
    build: { write: false, minify: false, rollupOptions: { input: entry, output: { format: "iife" } } },
  });
  assert.ok(!Array.isArray(bundle) && "output" in bundle);
  const chunk = bundle.output.find(output => output.type === "chunk");
  assert.ok(chunk && chunk.type === "chunk");
  const css = readFileSync(join(root, "src/draw/draw.css"), "utf8");
  const file = join(directory, "draw.html");
  writeFileSync(file, `<!doctype html><html><head><meta charset="utf-8"><style>${css}</style></head>
    <body><div id="root"></div><pre id="result"></pre><script>${chunk.code.replaceAll("</script", "<\\/script")}</script></body></html>`);
  for (const reduced of [false, true]) {
    const browser = spawnSync(process.env.CHROME_BIN || "google-chrome", [
      "--headless", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage",
      `--user-data-dir=${join(directory, `profile-${reduced}`)}`,
      "--window-size=800,600", "--virtual-time-budget=3000",
      ...(reduced ? ["--force-prefers-reduced-motion"] : []),
      "--dump-dom", pathToFileURL(file).href,
    ], { encoding: "utf8", timeout: 30_000, maxBuffer: 8 * 1024 * 1024 });
    assert.equal(browser.status, 0, browser.error?.message || browser.stderr);
    const match = browser.stdout.match(/<pre id="result">([^<]+)<\/pre>/);
    assert.ok(match, "Browser did not return SVG metrics");
    const metrics = JSON.parse(match[1]);
    assert.equal(metrics.checked, 24);
    assert.equal(metrics.reduced, reduced);
    assert.deepEqual(metrics.failures, [], JSON.stringify(metrics));
    console.log(`PASS draw: ${metrics.checked} label/DPI cases, box/pointer/click timing, wrapped underlines, reduced-motion=${reduced}`);
  }
} finally {
  rmSync(directory, { recursive: true, force: true });
}
