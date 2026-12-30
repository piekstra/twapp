// Headless check of a follow-up's Start button, which names what its recorded
// size starts (a quick task, an effort, a session), in both themes and at each
// sidebar width. Native commands use synthetic sessions.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const snapshot = JSON.parse(await fs.readFile(new URL('./fixtures/quick-tasks.json', import.meta.url), 'utf8'));
const old = snapshot.sessions.find(s => s.key === '/work/old');
old.asks[0].size = 'quick';
old.asks[1].size = 'effort';
old.asks.push({ ...old.asks[1], id: 'f3', title: 'Write up the export runbook', size: undefined });
snapshot.selected = '/work/old';
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-followup-size-'));
await fs.mkdir(dir, { recursive: true });
const browser = await chromium.launch({ headless: true });
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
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
          if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
          if (cmd === 'get_configured_agent_providers') return ['claude'];
          if (cmd === 'get_notes' || cmd === 'get_session_history' || cmd === 'list_sessions') return [];
          if (cmd === 'get_ticket') return null;
          if (cmd === 'get_font_family_preference') return 'monospace';
          if (cmd === 'plugin:app|version') return '0.0.0';
          if (cmd === 'plugin:event|listen') return ++counter;
          if (cmd === 'plugin:event|unlisten') return null;
          window.__calls.push({ cmd, args });
          if (cmd === 'hub_ask_start_session') return '/work/tidy';
          return null;
        },
      };
    }, { theme, width, snapshot });
    await page.goto(process.env.TWAPP_URL || 'http://localhost:1420');
    await page.locator('.panel-row').filter({ hasText: /follow-up/i }).first().click();
    const rows = page.locator('.ask-row, .ask').filter({ has: page.locator('button', { hasText: /^Start / }) });
    await rows.first().waitFor();
    const labels = await page.locator('button', { hasText: /^Start (a session|a quick task|an effort)$/ }).allTextContents();
    assert.deepEqual(labels, ['Start a quick task', 'Start an effort', 'Start a session']);
    await page.getByRole('button', { name: 'Start an effort' }).click();
    assert.deepEqual(await page.evaluate(() => window.__calls.filter(c => c.cmd === 'hub_ask_start_session').map(c => c.args.id)), [old.asks[1].id]);
    const wide = await page.evaluate(() => [...document.querySelectorAll('.ask-actions button')].filter(b => b.scrollWidth > b.clientWidth + 1).map(b => b.textContent));
    assert.deepEqual(wide, [], 'no button is wider than its box');
    await page.screenshot({ path: path.join(dir, `followup-size-${theme}-${width}.png`) });
    await page.close();
  }
  console.log(`ok, screenshots in ${dir}`);
} finally {
  await browser.close();
}
