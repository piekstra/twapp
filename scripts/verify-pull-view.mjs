// Headless UI check of the pull request review view: opened from a pull
// request card's title and Review button, and from a link in the card's
// description, with each tab shown in both themes. Native commands use
// synthetic data (`fixtures/pull-view.json`, the Rust parser's output for its
// GitHub fixtures). PULL_VIEW_FIXTURE swaps in another view, such as a real
// one, for screenshots.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const view = JSON.parse(await fs.readFile(process.env.PULL_VIEW_FIXTURE || new URL('./fixtures/pull-view.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-pull-view-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
for (const s of snapshot.sessions) s.pulls = [{
  url: view.url, repo: view.repo, number: view.number, worked_on: true, mentions: 1,
  first_seen: '2030-01-02T09:00:00Z', last_seen: '2030-01-02T09:00:00Z', fetched_at: '2030-01-02T09:00:00Z',
  info: { title: view.title, state: view.state, head: view.head, author: view.author, updated_at: view.updated_at },
}];
const bodies = { [view.url]: `Follows ${view.url}/files#diff-1 and https://example.com/notes` };

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const viewport of [{ width: 1280, height: 900 }, { width: 820, height: 700 }]) {
    const page = await browser.newPage({ viewport, colorScheme: theme });
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, snapshot, bodies, view }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: 340, switcherCollapsedLanes: [] }));
      window.__THEME = theme;
      window.__fetches = [];
      window.__opened = [];
      let counter = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: () => ++counter,
        unregisterCallback: () => {},
        invoke: async (cmd, args) => {
          if (cmd === 'hub_snapshot') return structuredClone(snapshot);
          if (cmd === 'hub_pull_bodies') return { ...bodies };
          if (cmd === 'hub_pull_view') { window.__fetches.push(args.url); return structuredClone(view); }
          if (cmd === 'plugin:opener|open_url') { window.__opened.push(args.url); return null; }
          if (cmd === 'get_theme_preference') return theme;
          if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
          if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
          if (cmd === 'get_font_family_preference') return 'monospace';
          if (cmd === 'plugin:app|version') return '0.0.0';
          if (cmd === 'plugin:event|listen') return ++counter;
          return null;
        },
      };
    }, { theme, snapshot, bodies, view });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    const row = page.locator('.panel-row', { has: page.locator('.panel-row-label', { hasText: 'PRs' }) });
    await row.waitFor();
    await row.click();
    const card = page.locator('.pull-card').first();
    await card.locator('.pull-body').waitFor();
    const tag = `${theme}-${viewport.width}`;

    // The title opens the view; Escape closes it.
    await card.locator('button.pull-title').click();
    const dialog = page.getByRole('dialog', { name: 'Pull request' });
    await dialog.locator('.pull-view-title', { hasText: view.title }).waitFor();
    assert.deepEqual(await page.evaluate(() => window.__fetches), [view.url]);
    await page.screenshot({ path: path.join(dir, `conversation-${tag}.png`) });
    for (const tab of ['Files', 'Checks', 'Commits']) {
      await dialog.getByRole('tab', { name: new RegExp(`^${tab}`) }).click();
      await page.screenshot({ path: path.join(dir, `${tab.toLowerCase()}-${tag}.png`) });
    }
    // Nothing in the view is wider than its panel.
    const overflow = await page.evaluate(() => {
      const panel = document.querySelector('.pull-view').getBoundingClientRect();
      return [...document.querySelectorAll('.pull-view *')].filter((el) => {
        const r = el.getBoundingClientRect();
        return r.width > 0 && r.right > panel.right + 1 && !el.closest('.pull-view-file-body, .pull-view-tabs, .pull-view-markdown pre, .pull-view-markdown table');
      }).map((el) => el.className).slice(0, 5);
    });
    assert.deepEqual(overflow, [], `elements wider than the view at ${tag}`);
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached' });

    // So does Review, and a link to the pull request in the description;
    // "Open on GitHub" and other links still go to the browser.
    await card.getByRole('button', { name: 'Review' }).click();
    await dialog.waitFor();
    await page.keyboard.press('Escape');
    await card.locator('.pull-body a', { hasText: '/files#diff-1' }).click();
    await dialog.waitFor();
    await page.keyboard.press('Escape');
    await card.locator('.pull-body a', { hasText: 'example.com' }).click();
    await card.getByText('Open on GitHub').click();
    assert.equal(await dialog.count(), 0, 'other links leave the view closed');
    assert.deepEqual(await page.evaluate(() => window.__opened), ['https://example.com/notes', view.url]);
    assert.equal((await page.evaluate(() => window.__fetches)).length, 3);
    results.push({ tag });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
