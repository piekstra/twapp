// Headless UI check of the Pull requests tab: the snapshot holds no
// descriptions, so the tab reads them when it opens, and again when a pull
// request has been fetched since. Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-pull-text-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
const pull = (number, title, fetched_at) => ({
  url: `https://github.com/acme/web/pull/${number}`, repo: 'acme/web', number, worked_on: true, mentions: 1,
  first_seen: '2026-01-05T10:00:00Z', last_seen: '2026-01-05T10:00:00Z', fetched_at,
  info: { title, state: 'open', head: 'change', author: 'sample', updated_at: '2026-01-05T10:00:00Z' },
});
for (const s of snapshot.sessions) s.pulls = [pull(1, 'Add a page', '2026-01-05T10:00:00Z'), pull(2, 'Without a description', '2026-01-05T10:00:00Z')];
const bodies = { 'https://github.com/acme/web/pull/1': `First line\n\n${'A paragraph of the description.\n\n'.repeat(20)}` };

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) {
    const width = 340;
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, width, snapshot, bodies }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
      window.__THEME = theme;
      window.__snapshot = snapshot;
      window.__bodies = bodies;
      window.__reads = 0;
      window.__changed = [];
      const callbacks = {};
      let counter = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: (f) => { callbacks[++counter] = f; return counter; },
        unregisterCallback: () => {},
        invoke: async (cmd, args) => {
          if (cmd === 'hub_snapshot') return structuredClone(window.__snapshot);
          if (cmd === 'hub_pull_bodies') { window.__reads += 1; return { ...window.__bodies }; }
          if (cmd === 'get_theme_preference') return theme;
          if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
          if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
          if (cmd === 'get_font_family_preference') return 'monospace';
          if (cmd === 'plugin:app|version') return '0.0.0';
          if (cmd === 'plugin:event|listen') {
            if (args.event === 'hub:changed') window.__changed.push(callbacks[args.handler]);
            return ++counter;
          }
          return null;
        },
      };
    }, { theme, width, snapshot, bodies });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    const row = page.locator('.panel-row', { has: page.locator('.panel-row-label', { hasText: 'PRs' }) });
    await row.waitFor();
    assert.equal(await page.evaluate(() => window.__reads), 0, 'nothing is read before the tab opens');
    await row.click();
    const cards = page.locator('.pull-card');
    await cards.first().locator('.pull-body').waitFor();
    assert.match(await cards.first().locator('.pull-body').textContent(), /^First line/);
    assert.equal(await cards.nth(1).locator('.pull-body').count(), 0);
    await page.screenshot({ path: path.join(dir, `pull-text-${theme}.png`) });
    await cards.first().getByRole('button', { name: 'Show all' }).click();
    assert.equal(await cards.first().locator('.pull-body.expanded').count(), 1);
    // Fetched again with a new description, shown without reopening the tab.
    await page.evaluate(() => {
      window.__bodies['https://github.com/acme/web/pull/2'] = 'Written later';
      for (const s of window.__snapshot.sessions) s.pulls[1].fetched_at = '2026-01-05T11:00:00Z';
      for (const f of window.__changed) f({ event: 'hub:changed', payload: null });
    });
    await cards.nth(1).getByText('Written later').waitFor();
    results.push({ theme });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
