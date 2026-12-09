// Headless checks of quick tasks in the window: their mark in the session
// list, a done task's panel, the Done section and the new quick task form.
// Native commands use synthetic sessions.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const snapshot = JSON.parse(await fs.readFile(new URL('./fixtures/quick-tasks.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-quick-tasks-ui-'));
await fs.mkdir(dir, { recursive: true });
const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
    await page.clock.setFixedTime(new Date('2026-11-03T12:00:00Z'));
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, width, snapshot }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
      window.__calls = [];
      const callbacks = {};
      let counter = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
        transformCallback: (cb) => { callbacks[++counter] = cb; return counter; },
        unregisterCallback: () => {},
        invoke: async (cmd, args) => {
          if (cmd === 'hub_snapshot') return snapshot;
          if (cmd === 'hub_session_disk') return { running: false, sessions: [] };
          if (cmd === 'hub_outside_agents') return [];
          if (cmd === 'get_theme_preference') return theme;
          if (cmd === 'get_global_config') return { agent_providers: ['claude', 'codex'] };
          if (cmd === 'get_configured_agent_providers') return ['claude', 'codex'];
          if (cmd === 'get_notes' || cmd === 'get_session_history' || cmd === 'list_sessions') return [];
          if (cmd === 'get_ticket') return null;
          if (cmd === 'get_font_family_preference') return 'monospace';
          if (cmd === 'plugin:app|version') return '0.0.0';
          if (cmd === 'plugin:event|listen') return ++counter;
          if (cmd === 'plugin:event|unlisten') return null;
          window.__calls.push({ cmd, args });
          if (cmd === 'create_and_launch_session') return '/work/quick-tasks/help-lee';
          return null;
        },
      };
    }, { theme, width, snapshot });
    await page.goto(process.env.TWAPP_URL || 'http://localhost:1420');
    const sidebar = page.locator('.rail-switcher.rail-part-list');
    await sidebar.waitFor();

    // Each live quick task carries the mark; the one marked done says what happens next.
    const marks = sidebar.locator('.rail-row .quick-mark');
    assert.equal(await marks.count(), 3);
    assert.deepEqual(await marks.evaluateAll(els => els.map(e => e.getAttribute('aria-label'))).then(l => l.sort()), ['Quick task', 'Quick task, done', 'Quick task, done']);
    const doneRow = sidebar.locator('.rail-row').filter({ hasText: 'Rotate the staging webhook secret' });
    assert.equal(await doneRow.locator('.rail-done-note').textContent(), 'Done, archived when you leave it');
    const heldRow = sidebar.locator('.rail-row').filter({ hasText: 'Old investigation' });
    assert.equal(await heldRow.locator('.rail-done-note').textContent(), 'Done, kept open by 2 follow-ups');

    // The selected done task's panel shows the summary and offers to keep it.
    const quickState = page.locator('.quick-state.done');
    await quickState.waitFor();
    assert.match(await quickState.textContent(), /Quick task, done.*Marked done 5m ago/);
    assert.match(await quickState.locator('.quick-state-summary').textContent(), /PROJ-88 is Done\.$/);
    await quickState.getByRole('button', { name: 'Keep it' }).click();
    assert.deepEqual(await page.evaluate(() => window.__calls.filter(c => c.cmd === 'hub_keep_task')),
      [{ cmd: 'hub_keep_task', args: { key: '/work/quick-tasks/help-sam-2' } }]);

    // Done lists the last week's completed tasks, newest first; one opens to its summary and Reopen.
    const done = sidebar.locator('.lane-done');
    assert.equal(await done.locator('.lane-head .count').textContent(), '3');
    assert.deepEqual(await done.locator('.done-name').allTextContents(), ['Check why the nightly ledger export skipped Tuesday', 'Help Ana', 'Draft the release notes']);
    // A task whose copy is still being written cannot be reopened yet.
    const saving = done.locator('.done-row').nth(2);
    await saving.locator('.done-row-head').click();
    assert.equal(await saving.getByRole('button', { name: 'Reopen' }).isDisabled(), true);
    assert.match(await saving.locator('.done-hint').textContent(), /^Saving its conversation/);
    // A task whose conversation was not copied says so once opened.
    const second = done.locator('.done-row').nth(1);
    await second.locator('.done-row-head').click();
    assert.match(await second.locator('.done-copy-failed').textContent(), /not copied \(Read-only file system \(os error 30\)\)/);
    assert.equal(await done.locator('.done-copy-failed').count(), 1);
    assert.deepEqual(await sidebar.evaluate(el => {
      const right = el.getBoundingClientRect().right;
      return [...el.querySelectorAll('.done-copy-failed')].filter(e => e.getBoundingClientRect().right > right + 1).length;
    }), 0, 'the copy failure stays inside the sidebar');
    await second.locator('.done-copy-failed').scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(dir, `quick-copy-failed-${theme}-${width}.png`) });
    const first = done.locator('.done-row').first();
    await first.locator('.done-row-head').click();
    await first.getByRole('button', { name: 'Reopen' }).waitFor();
    assert.match(await first.locator('.done-summary').textContent(), /github\.com…\/57.*No ticket needed/);

    const overflow = await sidebar.evaluate(el => {
      const box = el.getBoundingClientRect();
      return [...el.querySelectorAll('.rail-row, .done-row, .done-actions, .done-summary, .quick-mark')]
        .filter(e => e.getBoundingClientRect().right > box.right + 1).map(e => e.className);
    });
    const quickStateOverflow = () => page.locator('.quick-state').evaluate(el => {
      const box = el.parentElement.getBoundingClientRect();
      return [...el.querySelectorAll('*')].filter(e => e.getBoundingClientRect().right > box.right + 1).map(e => e.className);
    });
    const panelOverflow = await quickStateOverflow();
    assert.deepEqual(overflow, [], 'nothing in the sidebar runs past it');
    assert.deepEqual(panelOverflow, [], 'nothing in the quick task state runs past the panel');
    await page.screenshot({ path: path.join(dir, `quick-${theme}-${width}.png`) });
    await sidebar.evaluate(el => { el.querySelector('.rail-list').scrollTop = 0; });
    await page.screenshot({ path: path.join(dir, `quick-list-${theme}-${width}.png`) });

    // A done task with open follow-ups says in its panel that they hold it.
    await heldRow.click();
    await quickState.filter({ hasText: 'Kept open by 2 follow-ups until handled, then archived once you leave it, and listed under Done.' }).waitFor();
    assert.deepEqual(await quickStateOverflow(), [], 'nothing in the held task state runs past the panel');
    await page.screenshot({ path: path.join(dir, `quick-held-${theme}-${width}.png`) });

    await first.getByRole('button', { name: 'Reopen' }).click();
    await page.waitForFunction(() => window.__calls.some(c => c.cmd === 'hub_reopen_task'));
    assert.deepEqual(await page.evaluate(() => window.__calls.filter(c => c.cmd === 'hub_reopen_task')),
      [{ cmd: 'hub_reopen_task', args: { key: '/work/quick-tasks/check-ledger' } }]);

    // New quick task in the command palette opens the form set to a quick
    // task, which starts one with its brief.
    await page.locator('.rail-header-actions button[title="Switch or open (⌘K)"]').first().click();
    await page.keyboard.type('new quick task');
    await page.keyboard.press('Enter');
    assert.equal(await page.locator('.launcher-title h1').textContent(), 'New Quick Task');
    assert.equal(await page.getByRole('radio', { name: 'Quick task' }).getAttribute('aria-checked'), 'true');
    // Back, then New session, opens a regular session's form.
    await page.locator('.launcher-back-btn').click();
    await page.locator('.launcher-action-btn[title="New session"]').click();
    assert.equal(await page.locator('.launcher-title h1').textContent(), 'New Session');
    assert.equal(await page.getByRole('radio', { name: 'Quick task' }).getAttribute('aria-checked'), 'false');
    assert.equal(await page.locator('#new-session-brief').count(), 0);
    await page.getByRole('radio', { name: 'Quick task' }).click();
    await page.locator('#new-session-name').fill('help Lee');
    await page.locator('#new-session-name').press('Enter');
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'new-session-brief', 'Enter in the name moves on to the brief');
    assert.equal(await page.evaluate(() => window.__calls.some(c => c.cmd === 'create_and_launch_session')), false, 'and starts nothing');
    await page.locator('#new-session-brief').fill('Lee needs the two payout migrations run in uat: https://example.slack.com/archives/C1/p1');
    await page.screenshot({ path: path.join(dir, `quick-form-${theme}-${width}.png`) });
    await page.getByRole('button', { name: 'Start quick task' }).click();
    await page.waitForFunction(() => window.__calls.some(c => c.cmd === 'create_and_launch_session'));
    const created = await page.evaluate(() => window.__calls.find(c => c.cmd === 'create_and_launch_session').args);
    assert.equal(created.name, 'help Lee');
    assert.equal(created.quick, true);
    assert.equal(created.brief, 'Lee needs the two payout migrations run in uat: https://example.slack.com/archives/C1/p1');
    results.push({ theme, width, marks: 3, done: 3, overflow: overflow.length + panelOverflow.length });
    await page.close();
  }
} finally {
  await browser.close();
}
console.log(JSON.stringify({ dir, results }, null, 2));
