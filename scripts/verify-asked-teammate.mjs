// Headless UI check of a decision asked of a teammate (`decision add --ask`):
// listed under Waiting on teammates with who was asked, counted apart from
// the user's own decisions, nothing wider than the For you dialog, and no
// card over the session for it. Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-asked-'));
await fs.mkdir(dir, { recursive: true });

const created = new Date(Date.now() - 3 * 60_000).toISOString();
const asked = {
  id: 'c1a1', kind: 'decision', title: 'May I take your merged change to the importer to production in my release this afternoon?', status: 'open', created_at: created,
  context: 'The release carries five merged pull requests; yours is the only one I did not write.', options: ['Yes, take it', 'No, hold it back'],
  asked: [{ id: 'U0DANA0001', name: 'Dana Longname-Example' }, { id: 'U0SAM00001', name: 'Sam' }],
};
const own = { id: 'c1a2', kind: 'decision', title: 'Which release name?', status: 'open', created_at: created, options: ['Harbor', 'Lagoon'] };
const action = { id: 'c1a3', kind: 'action', title: 'Answer the keychain dialog', status: 'open', created_at: created };

function snapshotWith(asks) {
  const snapshot = structuredClone(base);
  const session = snapshot.sessions.find((s) => s.key === snapshot.selected) ?? snapshot.sessions[0];
  session.asks = asks;
  session.slack = { route: 'team', label: 'Team #decisions', state: 'ok', error: null, posted: { c1a1: 'https://example.slack.com/archives/C0TEST0001/p1790000000000001' }, held: ['c1a2'] };
  return snapshot;
}

async function open(browser, theme, width, snapshot) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
  await page.route('https://api.github.com/**', r => r.abort());
  await page.addInitScript(({ theme, width, snapshot }) => {
    localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
    window.__THEME = theme;
    let counter = 0;
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback: () => ++counter,
      unregisterCallback: () => {},
      invoke: async (cmd) => {
        if (cmd === 'hub_snapshot') return snapshot;
        if (cmd === 'get_theme_preference') return theme;
        if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
        if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
        if (cmd === 'get_font_family_preference') return 'monospace';
        if (cmd === 'plugin:app|version') return '0.0.0';
        if (cmd === 'plugin:event|listen') return ++counter;
        return null;
      },
    };
  }, { theme, width, snapshot });
  await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
  return page;
}

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await open(browser, theme, width, snapshotWith([asked, own, action]));
    const forYou = page.locator('.panel-row', { hasText: 'For you' });
    await forYou.waitFor();
    assert.match(await forYou.innerText(), /1 decision · 1 action · 1 waiting on a teammate/);
    await page.screenshot({ path: path.join(dir, `asked-panel-${theme}-${width}.png`) });
    await forYou.click();
    const dialog = page.locator('.details-panel');
    const group = dialog.locator('.ask-group', { hasText: 'Waiting on teammates' });
    await group.waitFor();
    assert.equal(await group.locator('.ask-row').count(), 1);
    assert.equal(
      await group.locator('.ask-note').first().innerText(),
      'Asked of Dana Longname-Example and Sam in Slack; waiting on their answer. You can still answer or drop it.',
    );
    assert.equal(await group.locator('.ask-note').nth(-1).innerText(), 'In Slack: Team #decisions');
    assert.equal(await dialog.locator('.ask-group', { has: page.locator('.ask-group-head', { hasText: /^Decisions/ }) }).locator('.ask-row').count(), 1, "the user's own decision stays under Decisions");
    const outside = await dialog.evaluate((panel) => {
      const box = panel.getBoundingClientRect();
      return [...panel.querySelectorAll('.ask-row *')].filter((e) => {
        const r = e.getBoundingClientRect();
        return r.width > 0 && (r.left < box.left - 1 || r.right > box.right + 1);
      }).map((e) => e.className || e.tagName);
    });
    assert.deepEqual(outside, [], `everything stays inside the dialog (${theme}, ${width})`);
    await page.screenshot({ path: path.join(dir, `asked-list-${theme}-${width}.png`) });
    await page.close();

    // Only the teammate's decision open: no card over the session.
    const alone = await open(browser, theme, width, snapshotWith([asked]));
    await alone.locator('.panel-row', { hasText: 'For you' }).waitFor();
    await alone.waitForTimeout(1500);
    assert.equal(await alone.locator('.ask-card').count(), 0, 'no card pops up for a decision asked of a teammate');
    await alone.screenshot({ path: path.join(dir, `asked-alone-${theme}-${width}.png`) });
    await alone.close();
    results.push({ theme, width });
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
