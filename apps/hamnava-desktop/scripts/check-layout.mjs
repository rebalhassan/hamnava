// Real Chromium layout regression; no native IPC, provider or model downloads.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";

const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
const directory = mkdtempSync(join(tmpdir(), "hamnava-layout-"));
try {
  const file = join(directory, "layout.html");
  const fixture = `<!doctype html><html><head><style>${css}</style></head><body>
  <div id="root"><div class="st-page"><h1>Settings</h1>
  ${Array.from({length: 6}, () => '<section class="st-card" style="height:180px">Settings content</section>').join("")}
  <button id="download">Download model</button><footer class="st-footer"><button>Save</button></footer></div></div>
  <script>
    const settings = document.querySelector('.st-page');
    const scrollable = settings.scrollHeight > settings.clientHeight && ['auto','scroll'].includes(getComputedStyle(settings).overflowY);
    settings.scrollTop = settings.scrollHeight;
    const download = document.querySelector('#download').getBoundingClientRect();
    const reachable = settings.scrollTop > 0 && download.top >= 0 && download.bottom <= innerHeight;
    const width = settings.getBoundingClientRect().width;
    document.querySelector('#root').innerHTML = '<div class="pet-root wide"><div class="pet-below"><form class="chat-bar"><span class="chat-bar-snip"><img alt="attached" width="48" height="28"></span><input aria-label="Message" value="A long reviewed draft must not resize the bar"><button class="chat-bar-action" type="button">Mic</button><button class="chat-bar-action" type="button">Snip</button><button class="chat-bar-send">↑</button></form></div></div>';
    const bar = document.querySelector('.chat-bar').getBoundingClientRect();
    const input = document.querySelector('.chat-bar input').getBoundingClientRect();
    const controls = [...document.querySelectorAll('.chat-bar button')].map(el => el.getBoundingClientRect());
    const result = {scrollable, reachable, settingsWidth: width, viewportWidth: innerWidth, viewportHeight: innerHeight, barHeight: bar.height, barWidth: bar.width, inputWidth: input.width, controlsFit: controls.every(rect => rect.left >= bar.left && rect.right <= bar.right && rect.top >= bar.top && rect.bottom <= bar.bottom)};
    parent.document.getElementById('result').textContent = JSON.stringify(result);
  </script></body></html>`;
  for (const viewport of ["520,640", "420,480", "1040,1280"]) {
    const [width, height] = viewport.split(",").map(Number);
    // Chromium clamps small top-level windows; an iframe supplies the exact CSS viewport.
    const markup = JSON.stringify(fixture).replaceAll("<", "\\u003c");
    writeFileSync(file, `<!doctype html><body><pre id="result"></pre><script>
      const frame = document.createElement('iframe');
      frame.style.cssText = 'width:${width}px;height:${height}px;border:0';
      document.body.appendChild(frame);
      frame.contentDocument.open(); frame.contentDocument.write(${markup}); frame.contentDocument.close();
    </script></body>`);
    const result = spawnSync(process.env.CHROME_BIN || "google-chrome", [
      "--headless", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage",
      `--user-data-dir=${join(directory, `profile-${width}`)}`,
      `--window-size=${viewport}`, "--dump-dom", pathToFileURL(file).href,
    ], { encoding: "utf8", timeout: 20_000 });
    assert.equal(result.status, 0, result.error?.message || result.stderr);
    const match = result.stdout.match(/<pre id="result">([^<]+)<\/pre>/);
    assert.ok(match, "Browser did not return layout metrics");
    const metrics = JSON.parse(match[1]);
    assert.equal(metrics.viewportWidth, width, "Browser did not use the requested CSS width");
    assert.equal(metrics.viewportHeight, height, "Browser did not use the requested CSS height");
    assert.ok(metrics.scrollable, `Settings cannot scroll: ${JSON.stringify(metrics)}`);
    assert.ok(metrics.reachable, `Model download is clipped: ${JSON.stringify(metrics)}`);
    assert.ok(metrics.settingsWidth <= metrics.viewportWidth, "Settings overflows horizontally");
    assert.ok(metrics.barHeight <= 44, `ChatBar stretched: ${JSON.stringify(metrics)}`);
    assert.equal(metrics.barWidth, 344);
    assert.ok(metrics.inputWidth >= 120 && metrics.controlsFit, `ChatBar controls clipped: ${JSON.stringify(metrics)}`);
    console.log(`PASS ${viewport}: ${JSON.stringify(metrics)}`);
  }
} finally {
  rmSync(directory, {recursive: true, force: true});
}
