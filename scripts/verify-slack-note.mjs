// Headless UI check of the note on a stopped Slack route: one for the route,
// not one per session, with its reason, inside the main area at each width.
// Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-slack-note-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
const error = 'slck messages thread did not answer within 30s; it may be waiting on a keychain prompt';
const stopped = { route: 'home', label: 'Example workspace #decisions-home', state: 'stopped', error };
// Two sessions on the stopped route, the others on one that works.
snapshot.sessions.forEach((s, i) => { s.slack = i < 2 ? stopped : { route: 'dev', label: 'Example workspace #decisions-dev', state: 'ok', error: null }; });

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
          if (cmd === 'hub_slack_resume') { window.__calls.push(args.route); return null; }
          return null;
        },
      };
    }, { theme, width, snapshot });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    const note = page.locator('.restart-note');
    await note.waitFor();
    assert.equal(await note.count(), 1);
    assert.equal(await note.locator('.restart-note-text').textContent(), 'Slack stopped for Example workspace #decisions-home: new questions and answers there wait');
    assert.equal(await note.locator('.slack-note-why').textContent(), error);
    const outside = await page.evaluate(() => {
      const main = document.querySelector('.hub-main').getBoundingClientRect();
      const box = document.querySelector('.restart-note').getBoundingClientRect();
      const over = (r, b) => r.width > 0 && (r.left < b.left - 1 || r.right > b.right + 1);
      return [...document.querySelectorAll('.restart-note *')].filter((e) => over(e.getBoundingClientRect(), box)).map((e) => e.className || e.tagName)
        .concat(over(box, main) ? ['the note leaves the main area'] : []);
    });
    assert.deepEqual(outside, [], `${theme}, ${width}`);
    await page.screenshot({ path: path.join(dir, `slack-note-${theme}-${width}.png`) });
    await note.getByRole('button', { name: 'Try again' }).click();
    // Still focused, and a second press asks nothing more.
    const trying = note.getByRole('button', { name: 'Trying…: Slack Example workspace #decisions-home' });
    assert.equal(await trying.evaluate((e) => e === document.activeElement && e.getAttribute('aria-disabled') === 'true'), true);
    await page.keyboard.press('Enter');
    assert.deepEqual(await page.evaluate(() => window.__calls), ['home']);
    await note.getByRole('button', { name: 'Dismiss' }).click();
    assert.equal(await note.count(), 0);
    results.push({ theme, width });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
