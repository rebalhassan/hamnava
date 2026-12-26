// Scoped Chromium regression for the compact voice box; no native IPC.
// Run: node apps/hamnava-desktop/scripts/check-voice-layout.mjs
import assert from "node:assert/strict";
import { readFileSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";

const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
const directory = mkdtempSync(join(tmpdir(), "hamnava-voice-layout-"));
try {
  const file = join(directory, "voice.html");
  writeFileSync(file, `<!doctype html><style>${css}</style><div class="pet-root wide"><div class="pet-below"></div></div><pre id="result"></pre><script>
    const metrics = [];
    for (const status of ['Listening · 1s', 'Listening · 55s · 5s left', 'Starting microphone…', 'Transcribing…']) {
      document.querySelector('.pet-below').innerHTML = '<div class="voice-control"><div class="voice-indicator" role="status"><span>' + status + '</span><span class="voice-wave" data-pulsing="true" aria-hidden="true">' + '<span class="voice-wave-bar"></span>'.repeat(5) + '</span></div>' + (status === 'Transcribing…' ? '' : '<button>Stop</button>') + '<button aria-label="Cancel voice">×</button><small>Audio stays on this device</small></div>';
      document.querySelector('.voice-wave').dataset.pulsing = String(!status.startsWith('Listening'));
      const box = document.querySelector('.voice-control');
      const bounds = box.getBoundingClientRect();
      const parent = document.querySelector('.pet-below').getBoundingClientRect();
      const label = document.querySelector('.voice-indicator > span').getBoundingClientRect();
      const wave = document.querySelector('.voice-wave').getBoundingClientRect();
      const pieces = [...box.querySelectorAll('button, small, .voice-indicator')].map(el => el.getBoundingClientRect());
      metrics.push({status, width: bounds.width, centred: Math.abs((bounds.left + bounds.right) / 2 - (parent.left + parent.right) / 2) < 1, waveOnRight: wave.left >= label.right, controlsFit: pieces.every(rect => rect.left >= bounds.left && rect.right <= bounds.right && rect.top >= bounds.top && rect.bottom <= bounds.bottom), animation: getComputedStyle(document.querySelector('.voice-wave-bar')).animationName, background: getComputedStyle(box).backgroundColor, reduced: matchMedia('(prefers-reduced-motion: reduce)').matches});
    }
    document.querySelector('#result').textContent = JSON.stringify(metrics);
  </script>`);
  for (const reduced of [false, true]) {
    const result = spawnSync(process.env.CHROME_BIN || "google-chrome", [
      "--headless", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage",
      ...(reduced ? ["--force-prefers-reduced-motion"] : []),
      `--user-data-dir=${join(directory, reduced ? "reduced" : "normal")}`,
      "--dump-dom", pathToFileURL(file).href,
    ], { encoding: "utf8", timeout: 20_000 });
    assert.equal(result.status, 0, result.error?.message || result.stderr);
    const match = result.stdout.match(/<pre id="result">([^<]+)<\/pre>/);
    assert.ok(match, "Browser did not return voice metrics");
    const metrics = JSON.parse(match[1]);
    for (const voice of metrics) {
      assert.ok(voice.width < 300, `Voice box is too broad: ${JSON.stringify(voice)}`);
      assert.ok(voice.centred && voice.waveOnRight && voice.controlsFit, `Voice layout clipped or misaligned: ${JSON.stringify(voice)}`);
      assert.equal(voice.reduced, reduced);
      assert.equal(voice.animation, reduced ? "none" : voice.status.startsWith("Listening") ? "voice-wave-glow" : "voice-wave-pulse");
      assert.equal(voice.background, "rgba(20, 20, 24, 0.95)", "Preserve the black background");
    }
    console.log(`PASS ${reduced ? "reduced motion" : "normal motion"}: ${JSON.stringify(metrics)}`);
  }
} finally {
  rmSync(directory, { recursive: true, force: true });
}
