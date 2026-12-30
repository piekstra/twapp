// Headless UI check of the pull request review view: opened from a pull
// request card's title and Review button, and from a link in the card's
// description; its overview (where it stands, deployments, the description,
// the pictures, which open full size) and each other tab, in both themes and
// two window widths. Native commands use synthetic data
// (`fixtures/pull-view.json`, the Rust parser's output for its GitHub
// fixture). PULL_VIEW_FIXTURE swaps in another view, such as a real one, for
// screenshots; pictures are drawn locally, so nothing loads from the network.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const view = JSON.parse(await fs.readFile(process.env.PULL_VIEW_FIXTURE || new URL('./fixtures/pull-view.json', import.meta.url), 'utf8'));
// What a description says about itself, at its start and end: chips, not text.
const TRAILERS = !process.env.PULL_VIEW_FIXTURE;
if (TRAILERS) {
  view.body = `## [WEB-7]\n\n${view.body}\n\nRequires-Deployed: acme/api#41\nRollback: -\nModel: Some Model (1M context, high effort) in Some Harness.\n\n[WEB-7]: https://tracker.example/browse/WEB-7`;
}
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-pull-view-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
for (const s of snapshot.sessions) s.pulls = [{
  url: view.url, repo: view.repo, number: view.number, worked_on: true, mentions: 1,
  first_seen: '2030-01-02T09:00:00Z', last_seen: '2030-01-02T09:00:00Z', fetched_at: '2030-01-02T09:00:00Z',
  info: { title: view.title, state: view.state, head: view.head, author: view.author, updated_at: view.updated_at },
}];
const bodies = { [view.url]: `Follows ${view.url}/files#diff-1 and https://example.com/notes` };
const picture = (label) => `<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="700"><rect width="1200" height="700" fill="#e8eefc"/><rect x="60" y="60" width="1080" height="580" rx="24" fill="#fff" stroke="#3867f5" stroke-width="4"/><text x="600" y="370" font-family="sans-serif" font-size="56" text-anchor="middle" fill="#2a55d8">${label}</text></svg>`;

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const viewport of [{ width: 1280, height: 900 }, { width: 820, height: 700 }]) {
    const page = await browser.newPage({ viewport, colorScheme: theme });
    const outside = [];
    await page.route((u) => u.protocol === 'https:', (r) => {
      const url = r.request().url();
      if (/\.githubusercontent\.com\//.test(url)) return r.fulfill({ contentType: 'image/svg+xml', body: picture(decodeURIComponent(url.split('/').pop().split('?')[0])) });
      if (!url.startsWith('http://localhost')) outside.push(url);
      return r.abort();
    });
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
    await page.goto(process.env.TWAPP_URL || 'http://localhost:1420');
    const row = page.locator('.panel-row', { has: page.locator('.panel-row-label', { hasText: 'PRs' }) });
    await row.waitFor();
    await row.click();
    const card = page.locator('.pull-card').first();
    await card.locator('.pull-body').waitFor();
    const tag = `${theme}-${viewport.width}`;

    // The title opens the view on its overview, with focus inside it.
    await card.locator('button.pull-title').click();
    const dialog = page.locator('.pull-view[role="dialog"]');
    await dialog.locator('.pull-view-title', { hasText: view.title }).waitFor();
    // The dev server runs effects twice, so the view may read it twice.
    assert.deepEqual([...new Set(await page.evaluate(() => window.__fetches))], [view.url]);
    assert.equal(await dialog.getByRole('tab', { selected: true }).textContent(), 'Overview');
    assert.ok(await page.evaluate(() => document.querySelector('.pull-view').contains(document.activeElement)), 'focus moves into the view');
    if (view.pictures.length > 0) {
      await dialog.locator('.pull-view-overview .pull-view-picture img').first().evaluate((img) => img.decode());
      assert.equal(await dialog.locator('.pull-view-overview .pull-view-picture').count(), view.pictures.length);
    }
    if (TRAILERS) {
      const fields = dialog.locator('.pull-view-fields .pull-field');
      assert.deepEqual(await fields.allInnerTexts().then((t) => t.map((x) => x.replace(/\s+/g, ' ').replace(' : ', ': ').trim())), [
        'WEB-7',
        'Requires-Deployed: acme/api#41',
        'Rollback: -',
        'Model: Some Model 1M context · high effort · Some Harness',
      ]);
      const model = fields.nth(3);
      assert.equal(await model.getAttribute('title'), 'Some Model (1M context, high effort) in Some Harness', 'the whole line on hover');
      const lines = await model.evaluate((e) => Math.round(e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight)));
      assert.ok(lines <= 1, `the model chip stays on one line where there is room (${lines})`);
      assert.equal(await fields.nth(1).locator('a').getAttribute('href'), 'https://github.com/acme/api/pull/41');
      assert.equal(await fields.nth(2).evaluate((e) => e.classList.contains('pull-field-none') && !e.querySelector('ul, ol, h1, h2, blockquote')), true, 'a dash is a dimmed value, not a list');
      const text = await dialog.locator('.pull-view-overview .pull-view-markdown').first().innerText();
      assert.ok(!/Requires-Deployed|Model:|WEB-7/.test(text), 'they are not in the description as well');
      const head = await dialog.locator('.pull-view-head').boundingBox();
      for (const f of await fields.all()) {
        const b = await f.boundingBox();
        assert.ok(b.x >= head.x && b.x + b.width <= head.x + head.width + 1, 'each chip fits the head');
      }
    }
    // Nothing in the description loads a picture of its own.
    assert.equal(await dialog.locator('.pull-view-markdown img').count(), 0);
    await page.screenshot({ path: path.join(dir, `overview-${tag}.png`) });
    for (const tab of ['Conversation', 'Checks', 'Commits']) {
      await dialog.getByRole('tab', { name: new RegExp(`^${tab}`) }).click();
      if (tab === 'Conversation') {
        // What automation wrote, and what the forge hides, fold into one line per run.
        const quiet = view.timeline.filter((e) => e.from !== 'person').length;
        if (quiet > 0) {
          const run = dialog.locator('.pull-view-quiet').first();
          assert.equal(await run.locator('.pull-view-quiet-body').count(), 0, 'automation starts folded');
          await run.locator('.pull-view-quiet-head').click();
          await run.locator('.pull-view-quiet-body').waitFor();
          await page.screenshot({ path: path.join(dir, `conversation-automation-${tag}.png`) });
          await run.locator('.pull-view-quiet-head').click();
        }
      }
      await page.screenshot({ path: path.join(dir, `${tab.toLowerCase()}-${tag}.png`) });
    }
    // Arrow keys move between tabs.
    await dialog.getByRole('tab', { name: /^Commits/ }).press('ArrowRight');
    assert.equal(await dialog.getByRole('tab', { selected: true }).textContent(), 'Overview');
    // Nothing in the view shows past its panel: an element that runs on is
    // cut off by a parent that clips it (an ellipsis, a scrolling table).
    const overflow = await page.evaluate(() => {
      const panelEl = document.querySelector('.pull-view');
      const panel = panelEl.getBoundingClientRect();
      const clipped = (el) => {
        for (let p = el.parentElement; p && p !== panelEl; p = p.parentElement) {
          if (getComputedStyle(p).overflowX !== 'visible' && p.getBoundingClientRect().right <= panel.right + 1) return true;
        }
        return false;
      };
      return [...panelEl.querySelectorAll('*')].filter((el) => {
        const r = el.getBoundingClientRect();
        return r.width > 0 && r.right > panel.right + 1 && !clipped(el);
      }).map((el) => el.className).slice(0, 5);
    });
    assert.deepEqual(overflow, [], `elements wider than the view at ${tag}`);
    // A picture opens full size above the view; Escape closes it first, then the view.
    if (view.pictures.length > 0) {
      await dialog.locator('.pull-view-overview .pull-view-picture-open').first().click();
      await page.locator('.file-preview-overlay:not(.pull-view-overlay) img').waitFor();
      await page.screenshot({ path: path.join(dir, `picture-${tag}.png`) });
      await page.keyboard.press('Escape');
      await page.locator('.file-preview-overlay:not(.pull-view-overlay)').waitFor({ state: 'detached' });
      assert.equal(await dialog.count(), 1, 'the view stays open under the picture');
      await dialog.focus();
    }
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached' });

    // So does Review, and a link to the pull request in the description;
    // "Open on GitHub" and other links still go to the browser.
    await card.getByRole('button', { name: 'Review', exact: true }).click();
    await dialog.waitFor();
    await page.keyboard.press('Escape');
    await card.locator('.pull-body a', { hasText: '/files#diff-1' }).click();
    await dialog.waitFor();
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached' });
    await card.locator('.pull-body a', { hasText: 'example.com' }).click();
    await card.getByText('Open on GitHub').click();
    assert.equal(await dialog.count(), 0, 'other links leave the view closed');
    assert.deepEqual(await page.evaluate(() => window.__opened), ['https://example.com/notes', view.url]);
    assert.deepEqual(outside.filter((u) => new URL(u).hostname !== 'api.github.com'), [], 'nothing loads from outside the forge');
    results.push({ tag });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
