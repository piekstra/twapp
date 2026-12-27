// Headless UI check of the note on a Codex session that has not got a message
// it is owed: which session, what and why, inside the main area at each
// width, and what its buttons ask for. Native commands use synthetic data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-owed-note-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
const why = 'Codex took it but started no turn with it.';
const text = 'Decision on: Approve the picture for the February film, the wide loop with the lamp?';
const session = snapshot.sessions[1];
session.not_arrived = { count: 1, since: '2026-12-27T00:54:14Z', text, why };

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, width, snapshot }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
      window.__THEME = theme;
      window.__calls = [];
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
          if (cmd === 'hub_owed_send' || cmd === 'hub_owed_drop') { window.__calls.push([cmd, args.key]); return null; }
          return null;
        },
      };
    }, { theme, width, snapshot });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    const note = page.locator('.restart-note');
    await note.waitFor();
    assert.equal(await note.count(), 1);
    assert.equal(await note.locator('.restart-note-text').textContent(), `A message has not reached ${session.name}: ${text}`);
    assert.equal(await note.locator('.slack-note-why').textContent(), why);
    const outside = await page.evaluate(() => {
      const main = document.querySelector('.hub-main').getBoundingClientRect();
      const box = document.querySelector('.restart-note').getBoundingClientRect();
      const over = (r, b) => r.width > 0 && (r.left < b.left - 1 || r.right > b.right + 1);
      return [...document.querySelectorAll('.restart-note *')].filter((e) => over(e.getBoundingClientRect(), box)).map((e) => e.className || e.tagName)
        .concat(over(box, main) ? ['the note leaves the main area'] : []);
    });
    assert.deepEqual(outside, [], `${theme}, ${width}`);
    await page.screenshot({ path: path.join(dir, `owed-note-${theme}-${width}.png`) });
    await note.getByRole('button', { name: 'Send again' }).click();
    await note.getByRole('button', { name: 'Already told' }).click();
    assert.deepEqual(await page.evaluate(() => window.__calls), [['hub_owed_send', session.key], ['hub_owed_drop', session.key]]);
    results.push({ theme, width });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
