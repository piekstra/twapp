// Headless checks of the eye on each lane of the session list that hides its
// stopped sessions; native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const snapshot = JSON.parse(await fs.readFile(new URL('./fixtures/hide-stopped.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-hide-stopped-ui-'));
await fs.mkdir(dir, { recursive: true });
const browser = await chromium.launch({ headless: true });
const results = [];
let contrast;
try {
  for (const theme of ['light', 'dark']) {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: theme });
    const page = await context.newPage();
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, snapshot }) => {
      if (!localStorage.getItem('twapp-layout')) {
        localStorage.setItem('twapp-layout', JSON.stringify({ version: 2, mode: 'split', collapsedLanes: ['blocked', 'parked'] }));
      }
      window.__selected = [];
      let counter = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: () => ++counter,
        unregisterCallback: () => {},
        invoke: async (cmd, args) => {
          if (cmd === 'hub_snapshot') return snapshot;
          if (cmd === 'hub_session_disk') return { running: false, sessions: [] };
          if (cmd === 'hub_outside_agents') return [];
          if (cmd === 'get_theme_preference') return theme;
          if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
          if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
          if (cmd === 'get_ticket') return null;
          if (cmd === 'get_font_family_preference') return 'monospace';
          if (cmd === 'plugin:app|version') return '0.0.0';
          if (cmd === 'plugin:event|listen') return ++counter;
          if (cmd === 'hub_select') window.__selected.push(args.key);
          return null;
        },
      };
    }, { theme, snapshot });

    const rail = page.locator('.rail-rail');
    const lane = (name) => rail.locator(`.lane-${name}`);
    const names = (name) => lane(name).locator('.rail-name').allInnerTexts();
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    await lane('priority').locator('.rail-row').first().waitFor();

    // Every stopped session shows until a lane's eye hides them.
    assert.deepEqual(await names('priority'), ['Alpha research', 'Beta cleanup', 'Gamma migration', 'Delta docs']);
    assert.equal(await lane('blocked').locator('.lane-eye').count(), 0, 'no eye on a lane with nothing stopped');
    const eye = lane('priority').locator('.lane-eye');
    assert.equal(await eye.getAttribute('title'), 'Hide the 2 stopped sessions in Priority');
    await page.screenshot({ path: path.join(dir, `before-${theme}.png`), clip: { x: 0, y: 0, width: 300, height: 420 } });

    await eye.click();
    assert.deepEqual(await names('priority'), ['Alpha research', 'Gamma migration']);
    assert.equal(await lane('priority').locator('.lane-head .count').innerText(), '2');
    assert.equal(await eye.innerText(), '2', 'the eye counts what it hides');
    assert.equal(await eye.getAttribute('aria-pressed'), 'true');
    assert.equal(await eye.getAttribute('aria-label'), 'Hide stopped sessions in Priority (2 hidden)');
    const box = await eye.boundingBox();
    assert.ok(box.width >= 24 && box.height >= 24, `eye target ${box.width}x${box.height}`);
    // The icon and its count against the rail, not hovered: at least 4.5:1.
    await page.mouse.move(900, 700);
    contrast = await eye.evaluate(el => {
      const lum = c => { const v = c.match(/[\d.]+/g).slice(0, 3).map(Number).map(x => { x /= 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return v[0] * 0.2126 + v[1] * 0.7152 + v[2] * 0.0722; };
      let bg = el; while (bg.parentElement && ['transparent', 'rgba(0, 0, 0, 0)'].includes(getComputedStyle(bg).backgroundColor)) bg = bg.parentElement;
      const f = lum(getComputedStyle(el).color), b = lum(getComputedStyle(bg).backgroundColor);
      return (Math.max(f, b) + 0.05) / (Math.min(f, b) + 0.05);
    });
    assert.ok(contrast >= 4.5, `eye contrast ${contrast.toFixed(2)}:1`);
    assert.equal(await names('background').then(n => n.length), 1, 'other lanes keep theirs');

    // A lane whose sessions are all stopped says so instead of looking empty.
    await lane('background').locator('.lane-eye').click();
    assert.equal(await lane('background').locator('.lane-empty').innerText(), '1 stopped session hidden');
    await page.screenshot({ path: path.join(dir, `hiding-${theme}.png`), clip: { x: 0, y: 0, width: 300, height: 420 } });

    // ⌘2 counts the rows that show, so it skips the hidden one.
    await page.keyboard.press('Meta+2');
    await page.waitForFunction(() => window.__selected.includes('/work/gamma'));

    // The choice is kept across launches.
    await page.reload();
    await lane('priority').locator('.rail-row').first().waitFor();
    assert.deepEqual(await names('priority'), ['Alpha research', 'Gamma migration']);

    // Showing them again restores the rows.
    await lane('priority').locator('.lane-eye').click();
    assert.equal((await names('priority')).length, 4);
    results.push({ theme, ok: true, contrast });
    await context.close();
  }
} finally {
  await browser.close();
}
console.log(JSON.stringify({ dir, results }, null, 2));
