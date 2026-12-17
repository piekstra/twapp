// Headless checks of the strip of images the agent showed under the terminal,
// the preview stepping through them, and the thumbnail on an image path in the
// terminal; native commands use synthetic session data and generated pictures.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const snapshot = JSON.parse(await fs.readFile(new URL('./fixtures/suspend-wake.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-turn-images-ui-'));
await fs.mkdir(dir, { recursive: true });

/** A 16×16 PNG of two colours in a pattern, as pixel art a design tool draws. */
function png(a, b, pattern) {
  const crcTable = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
  const crc = (buf) => { let c = 0xffffffff; for (const x of buf) c = crcTable[(c ^ x) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
  const chunk = (type, data) => { const len = Buffer.alloc(4); len.writeUInt32BE(data.length); const td = Buffer.concat([Buffer.from(type), data]); const c = Buffer.alloc(4); c.writeUInt32BE(crc(td)); return Buffer.concat([len, td, c]); };
  const size = 16;
  const raw = Buffer.alloc((size * 3 + 1) * size);
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    const colour = pattern(x, y) ? a : b;
    raw.set(colour, y * (size * 3 + 1) + 1 + x * 3);
  }
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(size, 0); ihdr.writeUInt32BE(size, 4); ihdr[8] = 8; ihdr[9] = 2;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', ihdr), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]).toString('base64');
}
const files = {
  '~/.cache/designs/espresso/preview.png': png([120, 72, 40], [250, 240, 225], (x, y) => (x - 8) ** 2 + (y - 8) ** 2 < 30),
  '~/.cache/designs/matcha/preview.png': png([90, 160, 70], [240, 250, 235], (x, y) => y > 5 && y < 13 && x > 3 && x < 12),
};
const render = png([200, 40, 60], [20, 20, 30], (x, y) => (x + y) % 4 < 2);
const file = (path, call) => ({ path, media_type: 'image/png', tool: 'Read', call, index: 0, at: 0 });
const images = (latest) => ({
  latest,
  images: [
    file('~/.cache/designs/espresso/preview.png', `${latest}-a`),
    file('~/.cache/designs/matcha/preview.png', `${latest}-b`),
    { path: null, media_type: 'image/png', tool: 'mcp__studio__preview', call: latest, index: 0, at: 0 },
  ],
});
// Drafts deleted once shown: the transcript still holds a copy of each.
const drafts = (count) => ({
  latest: `draft-${count - 1}`,
  images: Array.from({ length: count }, (_, i) => file(`/work/drafts/${i}.png`, `draft-${i}`)),
});

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: theme });
    const page = await context.newPage();
    await page.route('https://api.github.com/**', r => r.abort());
    let current = images('t1');
    await page.exposeFunction('__turn', () => current);
    await page.addInitScript(({ theme, snapshot, files, render }) => {
      const getContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
        return String(type).startsWith('webgl') ? null : getContext.call(this, type, ...rest);
      };
      snapshot.sessions.find(s => s.key === '/work/alpha').provider = 'codex';
      window.__writes = [];
      const callbacks = {};
      let counter = 0;
      const listeners = {};
      // The transcript grew.
      window.__grow = () => {
        snapshot.sessions.find(s => s.key === '/work/alpha').status.transcript_len += 1;
        for (const id of listeners['hub:changed'] ?? []) callbacks[id]?.({ event: 'hub:changed', id, payload: null });
      };
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: (cb) => { callbacks[++counter] = cb; return counter; },
        unregisterCallback: () => {},
        invoke: async (cmd, args) => {
          if (cmd === 'hub_write') window.__writes.push(args.data);
          if (cmd === 'hub_snapshot') return structuredClone(snapshot);
          if (cmd === 'hub_session_disk') return { running: false, sessions: [] };
          if (cmd === 'hub_outside_agents') return [];
          if (cmd === 'get_theme_preference') return theme;
          if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
          if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
          if (cmd === 'get_ticket') return null;
          if (cmd === 'get_font_family_preference') return 'monospace';
          if (cmd === 'plugin:app|version') return '0.0.0';
          if (cmd === 'plugin:event|listen') {
            (listeners[args.event] ??= []).push(args.handler);
            return ++counter;
          }
          if (cmd === 'hub_turn_images') {
            if (args.key !== '/work/alpha') return null;
            return window.__turn();
          }
          if (cmd === 'hub_turn_image') {
            window.__copies = [...(window.__copies ?? []), args.call];
            if (args.call === 'nowhere') throw "The session's transcript no longer holds this image";
            return `data:image/png;base64,${render}`;
          }
          if (cmd === 'read_file_base64') {
            if (window.__slow === args.path) await new Promise(r => setTimeout(r, 500));
            if (files[args.path]) return files[args.path];
            throw `File not found: ${args.path}`;
          }
          if (cmd === 'hub_start') {
            const text = '● The same designs.\r\n\r\n  › [image] ~/.cache/designs/espresso/preview.png (26.3KB)\r\n  › [image] ~/.cache/designs/gone.png (1KB)\r\n';
            const bytes = Array.from(new TextEncoder().encode(text));
            setTimeout(() => callbacks[args.channel.id]?.({ index: 0, message: bytes }), 20);
          }
          return null;
        },
      };
    }, { theme, snapshot, files, render });

    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    const strip = page.locator('.image-strip');
    await strip.waitFor();

    // Send the webview paste event through React and the real xterm listeners.
    const writes = await page.locator('.hub-terminal-host textarea').evaluate((input) => {
      window.__writes.length = 0;
      const paste = (image) => {
        const data = new DataTransfer();
        data.setData('text/plain', 'plain text');
        if (image) data.items.add(new File(['sample'], 'test.png', { type: 'image/png' }));
        input.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
      };
      paste(true);
      paste(false);
      return window.__writes;
    });
    assert.deepEqual(writes, ['\x16', 'plain text']);

    // The strip lists the turn's pictures: two files, one render with no file.
    assert.deepEqual(await strip.locator('.image-tile-name').allInnerTexts(), ['espresso/preview.png', 'matcha/preview.png', 'preview image']);
    await page.waitForFunction(() => {
      const tiles = document.querySelectorAll('.image-tile img.pixel');
      return tiles.length === 3 && [...tiles].every(i => i.complete && i.naturalWidth === 16);
    });
    assert.equal(await strip.locator('img.pixel').count(), 3, 'small pictures are drawn sharp');
    const overflow = await strip.evaluate(el => el.scrollWidth - el.clientWidth);
    assert.ok(overflow <= 0, `strip overflows by ${overflow}px`);
    await page.screenshot({ path: path.join(dir, `strip-${theme}.png`), clip: { x: 0, y: 420, width: 1280, height: 380 } });

    // Each tile is named by its visible text alone.
    assert.deepEqual(await strip.locator('.image-tile img').evaluateAll(els => els.map(e => e.getAttribute('alt'))), ['', '', '']);

    // A tile opens the preview, and the arrows step through the turn's pictures.
    await strip.locator('.image-tile').nth(1).click();
    const header = page.locator('.file-preview-header');
    await header.waitFor();
    const count = header.locator('.file-preview-gallery-count');
    assert.equal(await count.getAttribute('role'), 'status');
    assert.equal(await count.textContent(), '2 of 3: matcha/preview.png', 'a screen reader hears the position and the name');
    assert.equal(await header.locator('.file-preview-path').innerText(), '~/.cache/designs/matcha/preview.png');
    await page.locator('.file-preview-image img.pixel').waitFor();
    await page.screenshot({ path: path.join(dir, `preview-${theme}.png`) });
    await page.keyboard.press('ArrowRight');
    await page.waitForFunction(() => document.querySelector('.file-preview-gallery-count')?.textContent.startsWith('3 of 3'));
    assert.equal(await header.locator('.file-preview-path').innerText(), 'preview image.png');
    await page.keyboard.press('ArrowRight');
    await page.waitForFunction(() => document.querySelector('.file-preview-gallery-count')?.textContent.startsWith('1 of 3'));
    await page.keyboard.press('Escape');
    await header.waitFor({ state: 'detached' });

    // A slow read that finishes after the next picture showed, or after the
    // preview closed, is dropped.
    await page.evaluate(() => { window.__slow = '~/.cache/designs/matcha/preview.png'; });
    await strip.locator('.image-tile').nth(1).click();
    await page.keyboard.press('ArrowRight');
    await page.waitForTimeout(800);
    assert.equal(await header.locator('.file-preview-path').innerText(), 'preview image.png', 'the later picture stays');
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.press('Escape');
    await page.waitForTimeout(800);
    assert.equal(await header.count(), 0, 'a read finishing after close does not open the preview');
    await page.evaluate(() => { window.__slow = null; });

    // Resting the pointer on an image path in the terminal shows its picture;
    // a path whose file is gone shows nothing.
    const rowWith = (text) => page.evaluate((text) => {
      const screen = document.querySelector('.xterm-screen');
      const rows = [...document.querySelectorAll('.xterm-rows > div')];
      const at = rows.findIndex(r => r.textContent.includes(text));
      const row = rows[at].getBoundingClientRect();
      return { y: row.top + row.height / 2, column: rows[at].textContent.indexOf(text), left: screen.getBoundingClientRect().left };
    }, text);
    await page.waitForFunction(() => document.querySelector('.xterm-rows')?.textContent.includes('espresso/preview.png'));
    const charWidth = await page.evaluate(() => {
      const measure = document.querySelector('.xterm-char-measure-element');
      return measure ? measure.getBoundingClientRect().width / Math.max(1, measure.textContent.length) : 8.4;
    });
    const point = await rowWith('~/.cache/designs/espresso');
    await page.mouse.move(point.left + (point.column + 6) * charWidth, point.y);
    await page.locator('.image-hover img').waitFor({ timeout: 5000 });
    await page.screenshot({ path: path.join(dir, `hover-${theme}.png`), clip: { x: 0, y: 0, width: 900, height: 420 } });
    const gone = await rowWith('~/.cache/designs/gone.png');
    await page.mouse.move(gone.left + (gone.column + 6) * charWidth, gone.y);
    await page.waitForFunction(() => !document.querySelector('.image-hover'));

    // Closing keeps it closed for that turn, across a reload; a later turn's pictures show again.
    await strip.locator('.image-strip-close').click();
    await strip.waitFor({ state: 'detached' });
    await page.reload();
    await page.locator('.xterm-rows').waitFor();
    await page.waitForTimeout(800);
    assert.equal(await strip.count(), 0, 'a closed turn stays closed');
    // A later image's pictures: switching back to the session reads them at once.
    current = images('t2');
    await page.locator('.rail-row', { hasText: 'Beta cleanup' }).click();
    await page.locator('.rail-row', { hasText: 'Alpha research' }).click();
    await strip.waitFor();

    // Pictures whose files are gone show the copy the agent saw.
    const show = async (turn) => {
      current = turn;
      await page.locator('.rail-row', { hasText: 'Beta cleanup' }).click();
      await page.locator('.rail-row', { hasText: 'Alpha research' }).click();
      await page.waitForFunction((n) => Number(document.querySelector('.image-strip .count')?.textContent) === n, turn.images.length);
    };
    const tiles = strip.locator('.image-tile');
    await show({ latest: 'nowhere', images: [file('/work/drafts/0.png', 'draft-0'), file('/work/drafts/lost.png', 'nowhere')] });
    await tiles.nth(1).getByText('Not found').waitFor();
    await tiles.nth(0).locator('img').waitFor();
    await tiles.nth(0).click();
    await page.locator('.file-preview-image img').waitFor();
    assert.equal(await page.locator('.file-preview-note').innerText(), 'File not found: /work/drafts/0.png. This is the copy the agent saw.');
    assert.equal(await page.locator('.file-preview-error').count(), 0);
    await page.locator('.file-preview-image img.pixel').waitFor();
    await page.screenshot({ path: path.join(dir, `gone-${theme}.png`) });
    await page.keyboard.press('ArrowRight');
    await page.locator('.file-preview-error').waitFor();
    assert.equal(await page.locator('.file-preview-note').count(), 0, 'the note goes with its picture');
    await page.keyboard.press('Escape');

    // A long turn: the row rests on its newest picture and loads what shows.
    await show(drafts(30));
    const newest = tiles.last();
    await newest.locator('img').waitFor();
    const seen = (tile) => tile.evaluate(el => { const r = el.getBoundingClientRect(), p = el.parentElement.getBoundingClientRect(); return r.left >= p.left - 1 && r.right <= p.right + 1; });
    assert.ok(await seen(newest), 'the newest picture is in view');
    assert.ok(!(await page.evaluate(() => window.__copies)).includes('draft-5'), 'a picture far out of view is not loaded');
    await page.screenshot({ path: path.join(dir, `long-${theme}.png`), clip: { x: 0, y: 420, width: 1280, height: 380 } });

    // One more picture leaves the others as they are.
    await page.evaluate(() => document.querySelectorAll('.image-tile img').forEach(i => { i.dataset.before = 'yes'; }));
    const before = await page.locator('.image-tile img[data-before]').count();
    const added = drafts(31);
    current = added;
    const row = strip.locator('.image-strip-row');
    const settled = page.waitForFunction(() => document.querySelector('.image-strip .count')?.textContent === '31');
    await page.evaluate(() => window.__grow());
    await settled;
    assert.equal(await page.locator('.image-tile img[data-before]').count(), before, 'the pictures already shown are not drawn again');
    assert.ok(await seen(tiles.last()), 'the row follows the newest picture');

    // Scrolled back, it stays where it was left, and loads what is there.
    await row.evaluate(el => { el.scrollLeft = 0; });
    await tiles.first().locator('img').waitFor();
    results.push({ theme, ok: true });
    await context.close();
  }
} finally {
  await browser.close();
}
console.log(JSON.stringify({ dir, results }, null, 2));
