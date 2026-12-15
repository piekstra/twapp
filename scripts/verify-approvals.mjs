// Headless UI check of an approval request: the whole command, where it runs,
// Approve and Deny with what to change, nothing wider than the For you dialog.
// Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-approvals-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
const session = snapshot.sessions.find((s) => s.key === snapshot.selected) ?? snapshot.sessions[0];
const created = new Date(Date.now() - 3 * 60_000).toISOString();
const command = "git tag -s v0.2.0 -m 'v0.2.0' && git push origin v0.2.0 && gh release create v0.2.0 --repo example/a-tool-with-a-rather-long-name --generate-notes";
session.asks = [
  {
    id: 'b7c1', kind: 'approval', title: 'Publish v0.2.0 of the command-line tool', status: 'open', created_at: created,
    context: 'Publishes the release. A published tag cannot be taken back once someone has installed it.', command,
    cwd: '/Users/example/Dev/a-tool-with-a-rather-long-name/.claude/worktrees/release', expires_at: new Date(Date.now() + 3 * 3600_000).toISOString(),
  },
  { id: 'b7c2', kind: 'decision', title: 'Which release name?', status: 'open', created_at: created, options: ['Harbor', 'Lagoon'] },
  { id: 'b7c3', kind: 'action', title: 'Answer the keychain dialog', status: 'open', created_at: created },
];

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, width, snapshot }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
      window.__THEME = theme;
      window.__closed = [];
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
          if (cmd === 'hub_ask_close') { window.__closed.push(args); return false; }
          return null;
        },
      };
    }, { theme, width, snapshot });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    await page.locator('.panel-row', { hasText: 'For you' }).click();
    const dialog = page.locator('.details-panel');
    const row = dialog.locator('.ask-row.ask-approval');
    await row.waitFor();
    assert.equal(await row.locator('.ask-command code').textContent(), command, 'the whole command is shown');
    assert.deepEqual(await row.locator('button').allTextContents(), ['Copy', 'Approve', 'Deny']);
    const outside = await dialog.evaluate((panel) => {
      const box = panel.getBoundingClientRect();
      return [...panel.querySelectorAll('.ask-row *')].filter((e) => {
        const r = e.getBoundingClientRect();
        return r.width > 0 && (r.left < box.left - 1 || r.right > box.right + 1);
      }).map((e) => e.className || e.tagName);
    });
    assert.deepEqual(outside, [], `everything stays inside the dialog (${theme}, ${width})`);
    await page.screenshot({ path: path.join(dir, `approvals-${theme}-${width}.png`) });
    await row.getByRole('button', { name: 'Approve' }).click();
    await row.locator('input').fill('use the minor version');
    await row.getByRole('button', { name: 'Deny' }).click();
    await page.waitForFunction(() => window.__closed.length === 2);
    const closed = await page.evaluate(() => window.__closed);
    assert.deepEqual(closed.map((c) => [c.id, c.outcome, c.answer]), [['b7c1', 'done', null], ['b7c1', 'dropped', 'use the minor version']]);
    results.push({ theme, width });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
