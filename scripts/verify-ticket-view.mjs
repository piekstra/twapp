// Headless UI check of the ticket view: a ticket link in a pull request's
// description chips opens it above the review view, in both themes and two
// window widths; Escape closes it and leaves the review view; a link the
// backend cannot show (preview_ticket returns null) goes to the browser.
// Native commands use synthetic data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const view = JSON.parse(await fs.readFile(new URL('./fixtures/pull-view.json', import.meta.url), 'utf8'));
view.body = `## [WEB-7]\n\n${view.body}\n\nRelates-To: [WEB-8](https://other.example/browse/WEB-8)\n\n[WEB-7]: https://tracker.example/browse/WEB-7`;
const ticket = {
  source: 'jira', key: 'WEB-7', title: 'Cache rendered pages so the second visit is fast', type: 'Story', status: 'In Development',
  priority: 'Medium', points: '3', sprint: 'Sprint 42', epic: 'WEB-1: Faster pages', assignee: 'Sam Example',
  description: 'Pages render on every visit.\n\nCache each rendered page for five minutes, keyed by its path and the signed-in role, and drop it when the page changes.',
  url: 'https://tracker.example/browse/WEB-7',
};
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-ticket-view-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
for (const s of snapshot.sessions) s.pulls = [{
  url: view.url, repo: view.repo, number: view.number, worked_on: true, mentions: 1,
  first_seen: '2030-01-02T09:00:00Z', last_seen: '2030-01-02T09:00:00Z', fetched_at: '2030-01-02T09:00:00Z',
  info: { title: view.title, state: view.state, head: view.head, author: view.author, updated_at: view.updated_at },
}];

const browser = await chromium.launch({ headless: true });
let checked = 0;
try {
  for (const theme of ['light', 'dark']) for (const viewport of [{ width: 1280, height: 900 }, { width: 820, height: 700 }]) {
    const page = await browser.newPage({ viewport, colorScheme: theme });
    await page.route((u) => u.protocol === 'https:', (r) => r.abort());
    await page.addInitScript(({ theme, snapshot, view, ticket }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: 340, switcherCollapsedLanes: [] }));
      window.__THEME = theme;
      window.__opened = [];
      window.__previews = [];
      let counter = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: () => ++counter,
        unregisterCallback: () => {},
        invoke: async (cmd, args) => {
          if (cmd === 'hub_snapshot') return structuredClone(snapshot);
          if (cmd === 'hub_pull_bodies') return {};
          if (cmd === 'hub_pull_view') return structuredClone(view);
          if (cmd === 'preview_ticket') {
            window.__previews.push(args.url);
            return args.url.startsWith('https://tracker.example/') ? structuredClone(ticket) : null;
          }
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
    }, { theme, snapshot, view, ticket });
    await page.goto(process.env.TWAPP_URL || 'http://localhost:1420');
    const row = page.locator('.panel-row', { has: page.locator('.panel-row-label', { hasText: 'PRs' }) });
    await row.waitFor();
    await row.click();
    await page.locator('.pull-card button.pull-title').first().click();
    const pull = page.locator('.pull-view[role="dialog"]');
    await pull.locator('.pull-view-title', { hasText: view.title }).waitFor();
    const tag = `${theme}-${viewport.width}`;

    // The ticket chip opens the ticket view above the review view.
    await pull.locator('.pull-field a', { hasText: 'WEB-7' }).click();
    const dialog = page.locator('.ticket-view[role="dialog"]');
    await dialog.locator('.pull-view-title', { hasText: ticket.title }).waitFor();
    assert.deepEqual([...new Set(await page.evaluate(() => window.__previews))], ['https://tracker.example/browse/WEB-7']);
    assert.deepEqual(await page.evaluate(() => window.__opened), [], 'nothing opens in the browser');
    assert.equal(await dialog.locator('.ticket-key').textContent(), 'WEB-7');
    const facts = await dialog.locator('.ticket-view-facts > div').allInnerTexts();
    assert.deepEqual(facts.map((f) => f.replace(/\s+/g, ' ').trim()), ['Assignee Sam Example', 'Priority Medium', 'Sprint Sprint 42', 'Points 3', 'Parent WEB-1: Faster pages']);
    assert.match(await dialog.locator('.ticket-view-description').innerText(), /five minutes/);
    const box = await dialog.boundingBox();
    for (const el of await dialog.locator('.pull-view-title-row > *, .ticket-view-facts > div').all()) {
      const b = await el.boundingBox();
      if (!b || b.width === 0) continue;
      assert.ok(b.x >= box.x - 1 && b.x + b.width <= box.x + box.width + 1, 'fits the dialog');
    }
    await page.screenshot({ path: path.join(dir, `ticket-${tag}.png`) });
    // Tab and Shift+Tab stay inside the ticket view, over the review view.
    for (const key of ['Tab', 'Tab', 'Tab', 'Tab', 'Tab', 'Shift+Tab', 'Shift+Tab', 'Shift+Tab', 'Shift+Tab', 'Shift+Tab']) {
      await page.keyboard.press(key);
      assert.ok(await page.evaluate(() => document.querySelector('.ticket-view').contains(document.activeElement)), `${key} keeps focus in the ticket view`);
    }

    // Open in Jira goes to the browser; Escape closes the ticket and keeps the review view.
    await dialog.getByRole('button', { name: 'Open in Jira' }).click();
    assert.deepEqual(await page.evaluate(() => window.__opened), [ticket.url]);
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached' });
    assert.equal(await pull.count(), 1, 'the review view stays open');
    assert.equal(await page.evaluate(() => document.activeElement?.textContent), 'WEB-7', 'focus returns to the link that opened it');

    // Another site's ticket: the backend declines, so it goes to the browser.
    await page.evaluate(() => { window.__opened = []; });
    await pull.locator('.pull-field a', { hasText: 'WEB-8' }).click();
    await page.waitForFunction(() => window.__opened.length > 0);
    assert.deepEqual(await page.evaluate(() => window.__opened), ['https://other.example/browse/WEB-8']);
    assert.equal(await dialog.count(), 0);
    checked++;
    await page.close();
  }
} finally {
  await browser.close();
}
console.log(JSON.stringify({ artifacts: dir, checked }));
