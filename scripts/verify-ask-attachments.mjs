// Headless UI check of the files attached to a decision or an action: a
// thumbnail per picture (pixel art drawn sharp), the type of any other file,
// "Not found" for a file gone, all inside the For you dialog, and a click
// opening the file in the preview. Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-ask-attachments-'));
await fs.mkdir(dir, { recursive: true });

/** A square PNG of two colours in a pattern. */
function png(size, a, b, pattern) {
  const crcTable = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
  const crc = (buf) => { let c = 0xffffffff; for (const x of buf) c = crcTable[(c ^ x) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
  const chunk = (type, data) => { const len = Buffer.alloc(4); len.writeUInt32BE(data.length); const td = Buffer.concat([Buffer.from(type), data]); const c = Buffer.alloc(4); c.writeUInt32BE(crc(td)); return Buffer.concat([len, td, c]); };
  const raw = Buffer.alloc((size * 3 + 1) * size);
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    raw.set(pattern(x, y) ? a : b, y * (size * 3 + 1) + 1 + x * 3);
  }
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(size, 0); ihdr.writeUInt32BE(size, 4); ihdr[8] = 8; ihdr[9] = 2;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', ihdr), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]).toString('base64');
}

const art = '/work/designs/carnival-parade-float-final-version-with-beads.png';
const photo = '/work/designs/storefront-photo.png';
const files = {
  [art]: png(64, [120, 40, 160], [250, 200, 40], (x, y) => (x >> 3) % 2 === (y >> 3) % 2),
  [photo]: png(600, [40, 90, 160], [230, 235, 240], (x, y) => (x - 300) ** 2 + (y - 300) ** 2 < 200 ** 2),
};
const gone = '/work/designs/gone.png';
const clip = '/work/designs/walkthrough.mp4';

const snapshot = structuredClone(base);
const session = snapshot.sessions.find((s) => s.key === snapshot.selected) ?? snapshot.sessions[0];
const created = new Date(Date.now() - 3 * 60_000).toISOString();
session.asks = [
  {
    id: 'a2fc079a', kind: 'decision', title: 'Approve the carnival parade art for the playlist cover?', status: 'open', created_at: created,
    context: 'Three frames of the animation, and the storefront it sits beside.', options: ['Approve', 'Redo the beads'],
    attachments: [art, photo, gone, clip],
  },
  { id: '62c4e668', kind: 'action', title: 'Check the new layout on your phone', status: 'open', created_at: created, attachments: [photo] },
];

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, width, snapshot, files }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
      window.__THEME = theme;
      window.__reads = [];
      let counter = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: () => ++counter,
        unregisterCallback: () => {},
        invoke: async (cmd, args) => {
          if (cmd === 'hub_snapshot') return snapshot;
          if (cmd === 'get_theme_preference') return theme;
          if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
          if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
          if (cmd === 'get_font_family_preference') return 'monospace';
          if (cmd === 'plugin:app|version') return '0.0.0';
          if (cmd === 'plugin:event|listen') return ++counter;
          if (cmd === 'read_file_base64') {
            window.__reads.push(args.path);
            if (files[args.path]) return files[args.path];
            throw `File not found: ${args.path}`;
          }
          return null;
        },
      };
    }, { theme, width, snapshot, files });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    await page.locator('.panel-row', { hasText: 'For you' }).click();
    const dialog = page.locator('.details-panel');
    const decision = dialog.locator('.ask-row.ask-decision');
    await decision.locator('.ask-files .image-tile img').first().waitFor();
    await page.waitForFunction(() => document.querySelectorAll('.details-panel .ask-decision .ask-files img').length === 2);
    const tiles = decision.locator('.ask-files .image-tile');
    assert.equal(await tiles.count(), 4);
    assert.deepEqual(await tiles.locator('.image-tile-name').allTextContents(), [art, photo, gone, clip].map((p) => p.split('/').pop()));
    assert.equal(await tiles.nth(0).locator('img.pixel').count(), 1, '64-pixel art is drawn sharp');
    assert.equal(await tiles.nth(1).locator('img.pixel').count(), 0, 'a photo is scaled smoothly');
    assert.equal(await tiles.nth(2).locator('.image-tile-missing').textContent(), 'Not found');
    assert.equal(await tiles.nth(3).locator('.image-tile-missing').textContent(), 'MP4');
    assert.equal(await tiles.nth(3).getAttribute('title'), clip);
    assert.equal(await dialog.locator('.ask-row.ask-action .ask-files .image-tile').count(), 1);
    const fit = await dialog.evaluate((panel) => {
      const box = panel.getBoundingClientRect();
      return [...panel.querySelectorAll('.ask-files .image-tile')].every((t) => {
        const r = t.getBoundingClientRect();
        return r.left >= box.left - 1 && r.right <= box.right + 1;
      });
    });
    assert.ok(fit, `every tile stays inside the dialog (${theme}, ${width})`);
    await decision.screenshot({ path: path.join(dir, `decision-${theme}-${width}.png`) });
    const reads = await page.evaluate(() => window.__reads.length);
    await tiles.nth(0).click();
    await page.waitForFunction((n) => window.__reads.length > n, reads);
    assert.equal(await page.evaluate(() => window.__reads.at(-1)), art, 'a click opens the file in the preview');
    results.push({ theme, width, tiles: 4 });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
