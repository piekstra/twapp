// Headless checks of sessions listed under the session that started them:
// the rows each lane shows, the branch lines, the shortcuts, Show on its own,
// and the hide-stopped eye, in the sidebar and in the full rail.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const snapshot = JSON.parse(await fs.readFile(new URL('./fixtures/session-groups.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-session-groups-'));
await fs.mkdir(dir, { recursive: true });
const browser = await chromium.launch({ headless: true });
const results = [];

const open = async (theme, layout) => {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
  await page.clock.setFixedTime(new Date('2026-11-03T12:00:00Z'));
  await page.route('https://api.github.com/**', r => r.abort());
  await page.addInitScript(({ theme, layout, snapshot }) => {
    localStorage.setItem('twapp-layout', JSON.stringify(layout));
    window.__calls = [];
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
        if (cmd === 'get_configured_agent_providers') return ['claude'];
        if (cmd === 'get_notes' || cmd === 'get_session_history' || cmd === 'list_sessions') return [];
        if (cmd === 'get_ticket') return null;
        if (cmd === 'get_font_family_preference') return 'monospace';
        if (cmd === 'plugin:app|version') return '0.0.0';
        if (cmd === 'plugin:event|listen') return ++counter;
        if (cmd === 'plugin:event|unlisten') return null;
        window.__calls.push({ cmd, args });
        return null;
      },
    };
  }, { theme, layout, snapshot });
  await page.goto(process.env.TWAPP_URL || 'http://localhost:1420');
  return page;
};

// A row by its session's name, not by text naming its starter or effort.
const rowNamed = (list, name) =>
  list.locator('.rail-row').filter({ has: list.page().locator('.rail-name', { hasText: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}$`) }) });

// Each lane's rows as names, a nested one as "  name", the group's last as "  name.".
const lanes = (list) => list.evaluate(el => Object.fromEntries([...el.querySelectorAll('.lane')].map(l => [
  [...l.classList].find(c => c.startsWith('lane-') && c !== 'lane').slice(5),
  [...l.querySelectorAll('.rail-row')].map(r => {
    const name = r.querySelector('.rail-name').textContent;
    return r.classList.contains('nested') ? `  ${name}${r.classList.contains('nested-last') ? '.' : ''}` : name;
  }),
])));

const EXPECTED = {
  priority: [
    'Bank cutover for the partner sandbox',
    '  Fix the redirect URI',
    '  Run the payout migrations with a deliberately long session name',
    '  Check the export job.',
    'Release build',
  ],
  background: ['Reader scan across every repository', '  Write up the reader findings.', 'Docs refresh'],
  blocked: ['Waiting on the vendor', '  Draft the vendor reply.'],
  parked: [],
};

// The branch meets each nested row's state dot, and runs under its starter's dot.
const branchGaps = (list) => list.evaluate(el => {
  const gaps = [];
  let root = null;
  for (const row of el.querySelectorAll('.rail-row')) {
    const dot = row.querySelector('.state-dot').getBoundingClientRect();
    const box = row.getBoundingClientRect();
    if (!row.classList.contains('nested')) { root = dot; continue; }
    const after = getComputedStyle(row, '::after');
    const before = getComputedStyle(row, '::before');
    const branchY = box.top + parseFloat(after.top) + 0.5;
    const branchX = box.left + parseFloat(before.left) + 0.5;
    const branchEnd = box.left + parseFloat(after.left) + parseFloat(after.width);
    gaps.push({
      name: row.querySelector('.rail-name').textContent,
      y: Math.abs(branchY - (dot.top + dot.height / 2)),
      x: Math.abs(branchX - (root.left + root.width / 2)),
      reach: dot.left - branchEnd,
    });
  }
  return gaps;
});

const checkBranches = async (list, label) => {
  for (const g of await branchGaps(list)) {
    assert.ok(g.y <= 1, `${label}: the branch meets ${g.name}'s dot (off by ${g.y}px)`);
    assert.ok(g.x <= 1, `${label}: the branch runs under the starter's dot (off by ${g.x}px)`);
    assert.ok(g.reach >= 0 && g.reach <= 20, `${label}: the branch stops short of ${g.name}'s row (${g.reach}px)`);
  }
};

const overflowOf = (list) => list.evaluate(el => {
  const box = el.getBoundingClientRect();
  return [...el.querySelectorAll('.rail-row, .rail-row *')].filter(e => e.getBoundingClientRect().right > box.right + 1).map(e => e.className);
});

try {
  for (const theme of ['light', 'dark']) {
    for (const width of [260, 340, 480]) {
      const page = await open(theme, { version: 2, mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] });
      const list = page.locator('.rail-switcher.rail-part-list');
      await list.locator('.rail-row').first().waitFor();

      // Started sessions sit under their top-most starter, whatever their own
      // lane; one whose starter is not in the window stays in its own.
      assert.deepEqual(await lanes(list), EXPECTED);
      assert.deepEqual(await list.locator('.lane-head .count').allTextContents(), ['5', '3', '2', '0']);
      assert.equal(await list.locator('.lane-parked .lane-empty').textContent(), 'Drag a session here');
      await checkBranches(list, `${theme} ${width}`);
      const overflow = await overflowOf(list);
      assert.deepEqual(overflow, [], 'nothing in the list runs past it');

      // Shortcuts count down the list as shown, nested rows included.
      const shortcuts = await list.locator('.lane-priority .rail-row').evaluateAll(rows => rows.map(r => r.querySelector('.rail-shortcut')?.textContent ?? null));
      assert.deepEqual(shortcuts, ['⌘1', '⌘2', '⌘3', '⌘4', '⌘5']);
      await page.locator('body').click({ position: { x: 300, y: 300 } });
      const selects = () => page.evaluate(() => window.__calls.filter(c => c.cmd === 'hub_select').map(c => c.args.key));
      const before = (await selects()).length;
      await page.keyboard.press('Meta+3');
      await page.waitForFunction((n) => window.__calls.filter(c => c.cmd === 'hub_select').length > n, before);
      assert.equal((await selects()).at(-1), '/work/quick-tasks/migrations', '⌘3 selects the third row as shown');
      await page.screenshot({ path: path.join(dir, `groups-${theme}-${width}.png`) });

      // Show on its own is offered on a row listed under its starter, not on
      // a starter or on a session whose starter is not in the window.
      for (const name of ['Bank cutover for the partner sandbox', 'Docs refresh']) {
        await rowNamed(list, name).click({ button: 'right' });
        await page.locator('.context-menu').waitFor();
        assert.equal(await page.locator('.context-menu').getByText('Show on its own').count(), 0, name);
        await page.locator('body').click({ position: { x: 300, y: 300 } });
      }
      // The row nearest the bottom, so the menu has to move up to fit.
      await rowNamed(list, 'Write up the reader findings').click({ button: 'right' });
      const item = page.locator('.context-menu').getByRole('button', { name: /Show on its own/ });
      await item.waitFor();
      const menuBox = await page.locator('.context-menu').boundingBox();
      assert.ok(menuBox.y + menuBox.height <= 900 && menuBox.x + menuBox.width <= 1280, 'the menu opens inside the window');
      await page.screenshot({ path: path.join(dir, `groups-menu-${theme}-${width}.png`) });
      await item.click();
      assert.deepEqual(await page.evaluate(() => window.__calls.filter(c => c.cmd === 'hub_ungroup')), [{ cmd: 'hub_ungroup', args: { key: '/work/reader-notes' } }]);
      results.push({ theme, width, rows: Object.values(EXPECTED).flat().length, overflow: overflow.length });
      await page.close();
    }

    // The full rail, with Background's stopped sessions hidden: a hidden
    // session leaves its group.
    const page = await open(theme, { version: 2, mode: 'split', collapsedLanes: [], hideStoppedLanes: ['background'] });
    const rail = page.locator('.rail-rail');
    await rail.locator('.rail-row').first().waitFor();
    assert.deepEqual(await lanes(rail), { ...EXPECTED, background: ['Reader scan across every repository', 'Docs refresh'] });
    assert.equal(await rail.locator('.lane-background .lane-eye').innerText(), '1');
    await checkBranches(rail, `${theme} rail`);
    // A started session joins its starter's effort.
    const effort = await rowNamed(rail, 'Check the export job').locator('.rail-effort').textContent();
    assert.equal(effort, 'Bank cutover for the partner sandbox');
    assert.deepEqual(await overflowOf(rail), [], 'nothing in the rail runs past it');
    await page.screenshot({ path: path.join(dir, `groups-rail-${theme}.png`), clip: { x: 0, y: 0, width: 420, height: 900 } });

    // Screen readers hear which session a nested row is listed under,
    // and a nested row in another lane than its starter's names its own.
    assert.equal(await rowNamed(rail, 'Check the export job').locator('.sr-only').first().textContent(), ', listed under Bank cutover for the partner sandbox');
    assert.equal(await rowNamed(rail, 'Check the export job').locator('.rail-row-lane').textContent(), ', in Parked');
    assert.equal(await rowNamed(rail, 'Fix the redirect URI').locator('.rail-row-lane').count(), 0, 'same lane as its starter');
    const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter(c => c.cmd === cmd).map(c => c.args), cmd);

    // ⌥⌘↓ steps down the rows as shown: from the group's last row to the
    // next top-level row, not to the next session of its own lane.
    await rowNamed(rail, 'Check the export job').click();
    await page.keyboard.press('Alt+Meta+ArrowDown');
    assert.equal((await calls('hub_select')).at(-1).key, '/work/release');

    // Within its own group a drop reorders before a row of the same lane and
    // keeps the lane; a row of another lane, or a starter dropped on its own
    // group, is no target.
    await rowNamed(rail, 'Bank cutover for the partner sandbox').dragTo(rowNamed(rail, 'Check the export job'));
    assert.equal((await calls('hub_reorder')).length, 0, 'a starter dropped on its own group');
    await rowNamed(rail, 'Check the export job').dragTo(rowNamed(rail, 'Fix the redirect URI'));
    assert.equal((await calls('hub_reorder')).length, 0, 'a row of another lane in the group');
    await rowNamed(rail, 'Run the payout migrations with a deliberately long session name').dragTo(rowNamed(rail, 'Fix the redirect URI'));
    const inGroup = (await calls('hub_reorder')).at(-1).keys;
    assert.equal(inGroup[inGroup.indexOf('/work/quick-tasks/migrations') + 1], '/work/quick-tasks/redirect');
    assert.deepEqual((await lanes(rail)).priority.slice(0, 4), [
      'Bank cutover for the partner sandbox',
      '  Run the payout migrations with a deliberately long session name',
      '  Fix the redirect URI',
      '  Check the export job.',
    ]);
    assert.equal((await calls('hub_set_lane')).length, 0, 'it keeps its own lane');

    // Let go in the 1px gap between two rows of its group, a nested row stays in it.
    const reordersBefore = (await calls('hub_reorder')).length;
    const gapAbove = await rowNamed(rail, 'Check the export job').boundingBox();
    const from = await rowNamed(rail, 'Fix the redirect URI').boundingBox();
    await page.mouse.move(from.x + 60, from.y + 10);
    await page.mouse.down();
    await page.mouse.move(from.x + 60, Math.floor(gapAbove.y) - 1, { steps: 8 });
    await page.mouse.up();
    assert.equal((await calls('hub_reorder')).length, reordersBefore, 'no move');
    assert.equal((await calls('hub_ungroup')).length, 0, 'still in its group');

    // From outside, a drop on a row listed under its starter lands where a
    // drop on the starter would: just above it, in its lane.
    await rowNamed(rail, 'Docs refresh').dragTo(rowNamed(rail, 'Check the export job'));
    const reorder = (await calls('hub_reorder')).at(-1).keys;
    assert.equal(reorder[reorder.indexOf('/work/docs') + 1], '/work/cutover');
    assert.deepEqual(await calls('hub_set_lane'), [{ key: '/work/docs', lane: 'priority' }]);
    assert.equal((await lanes(rail)).priority[0], 'Docs refresh');

    // A nested row dragged out of its group leaves it and shows where it was dropped.
    await rowNamed(rail, 'Draft the vendor reply').dragTo(rowNamed(rail, 'Release build'));
    assert.deepEqual(await calls('hub_ungroup'), [{ key: '/work/vendor-reply' }]);
    assert.deepEqual((await lanes(rail)).priority.slice(-2), ['Draft the vendor reply', 'Release build']);
    assert.deepEqual((await lanes(rail)).blocked, ['Waiting on the vendor']);

    // The palette offers Show on its own for the selected session when it is
    // listed under another.
    await rowNamed(rail, 'Check the export job').click();
    await rail.locator('.rail-header-actions button[title="Switch or open (⌘K)"]').first().click();
    await page.keyboard.type('on its own');
    await page.getByText('Show Check the export job on its own').waitFor();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.__calls.filter(c => c.cmd === 'hub_ungroup').length === 2);
    assert.deepEqual((await calls('hub_ungroup')).at(-1), { key: '/work/quick-tasks/export' });
    assert.deepEqual((await lanes(rail)).parked, ['Check the export job']);

    // A nested row dropped on another lane's header leaves its group for that lane's end.
    await rowNamed(rail, 'Run the payout migrations with a deliberately long session name').dragTo(rail.locator('.lane-blocked .lane-head'));
    assert.deepEqual((await calls('hub_ungroup')).at(-1), { key: '/work/quick-tasks/migrations' });
    assert.deepEqual((await calls('hub_set_lane')).at(-1), { key: '/work/quick-tasks/migrations', lane: 'blocked' });
    assert.equal((await lanes(rail)).blocked.at(-1), 'Run the payout migrations with a deliberately long session name');
    results.push({ theme, layout: 'split' });
    await page.close();

    // In the narrowest full rail a nested row's name keeps room beside its lane label.
    const narrow = await open(theme, { version: 2, mode: 'split', railWidth: 200, collapsedLanes: [], hideStoppedLanes: [] });
    const thin = narrow.locator('.rail-rail');
    await thin.locator('.rail-row').first().waitFor();
    const nameWidths = await thin.locator('.rail-row.nested .rail-name').evaluateAll(els => els.map(e => e.getBoundingClientRect().width));
    assert.ok(nameWidths.every(w => w >= 50), `nested names ${nameWidths.map(Math.round).join(', ')}px wide`);
    assert.deepEqual(await overflowOf(thin), [], 'nothing in the narrow rail runs past it');
    await narrow.screenshot({ path: path.join(dir, `groups-rail-200-${theme}.png`), clip: { x: 0, y: 0, width: 300, height: 700 } });
    await narrow.close();
  }
} finally {
  await browser.close();
}
console.log(JSON.stringify({ dir, results }, null, 2));
