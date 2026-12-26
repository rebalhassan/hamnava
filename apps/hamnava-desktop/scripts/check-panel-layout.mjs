// Real Chromium panel sizing checks. No native IPC or model downloads.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";

const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
const directory = mkdtempSync(join(tmpdir(), "hamnava-panel-layout-"));
try {
  const file = join(directory, "layout.html");
  const fixture = `<!doctype html><html><head><style>${css}</style></head><body>
    <div class="pet-root"><div class="pet-above"></div><div class="pet-sprite"></div><div class="pet-below"></div></div>
    <script>
      const pet = document.querySelector('.pet-root');
      const result = { idleWidth: pet.offsetWidth, idleHeight: pet.offsetHeight };
      pet.classList.add('wide');
      document.querySelector('.pet-below').innerHTML = '<div class="chat-icons"><button class="chat-icon">Chat</button></div>';
      result.openWidth = pet.offsetWidth;
      result.iconHeight = pet.offsetHeight;
      document.querySelector('.pet-above').innerHTML = '<div class="bubble">A short reply</div>';
      result.replyHeight = pet.offsetHeight;
      document.querySelector('.bubble').innerHTML = 'A long streamed reply<br>'.repeat(100);
      result.longReplyHeight = pet.offsetHeight;
      result.bubbleHeight = document.querySelector('.bubble').offsetHeight;
      document.querySelector('.pet-below').innerHTML = '<form class="chat-bar"><div class="chat-bar-editor"><span class="chat-bar-snip"><img width="48" height="28" alt="Attached snip"></span><input value="A long draft should retain its full-width editor"></div><div class="chat-bar-controls"><button class="chat-bar-agent">A</button><button class="chat-bar-action">Mic</button><button class="chat-bar-action">Snip</button><button class="chat-bar-send">↑</button></div></form>';
      const bar = document.querySelector('.chat-bar').getBoundingClientRect();
      const input = document.querySelector('input').getBoundingClientRect();
      const controls = [...document.querySelectorAll('.chat-bar-controls button')].map(button => button.getBoundingClientRect());
      result.barWidth = bar.width;
      result.barHeight = bar.height;
      result.inputWidth = input.width;
      result.controlsBelow = controls.every(rect => rect.top >= input.bottom);
      result.controlsFit = controls.every(rect => rect.left >= bar.left && rect.right <= bar.right && rect.bottom <= bar.bottom);
      document.querySelector('.pet-above').innerHTML = '';
      document.querySelector('.pet-below').innerHTML = '';
      pet.classList.remove('wide');
      result.closedWidth = pet.offsetWidth;
      result.closedHeight = pet.offsetHeight;
      // Configured sprites wider than the chat must not be clipped.
      document.documentElement.style.setProperty('--sprite-size', '400px');
      pet.classList.add('wide');
      result.largeSpriteWidth = pet.offsetWidth;
      parent.document.getElementById('result').textContent = JSON.stringify(result);
    </script></body></html>`;
  for (const viewport of ["360,480", "520,640", "1040,1280"]) {
    const [width, height] = viewport.split(",").map(Number);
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
    assert.equal(metrics.idleWidth, 96, "Idle pet reserves empty horizontal space");
    assert.equal(metrics.idleHeight, 96, "Idle pet reserves empty vertical space");
    assert.equal(metrics.openWidth, 360);
    assert.ok(metrics.iconHeight > metrics.idleHeight, "Icon state did not grow");
    assert.ok(metrics.replyHeight > metrics.iconHeight, "Reply did not grow the window");
    assert.ok(metrics.longReplyHeight > metrics.replyHeight, "Streamed reply did not grow the window");
    assert.ok(metrics.bubbleHeight <= 160, "Long replies must scroll instead of growing without bound");
    assert.equal(metrics.barWidth, 344);
    assert.ok(metrics.barHeight > 44 && metrics.barHeight <= 96, "Composer must be two compact rows");
    assert.ok(metrics.inputWidth >= 260, "Attachment squeezes the editor");
    assert.ok(metrics.controlsBelow && metrics.controlsFit, "Controls must fit below the editor");
    assert.equal(metrics.closedWidth, 96);
    assert.equal(metrics.closedHeight, 96);
    assert.equal(metrics.largeSpriteWidth, 400);
    console.log(`PASS ${viewport}: ${JSON.stringify(metrics)}`);
  }
} finally {
  rmSync(directory, { recursive: true, force: true });
}
