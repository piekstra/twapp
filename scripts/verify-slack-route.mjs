// Headless UI check of the session panel's Slack line: the route a session's
// decisions and actions go to, "None" when it matches no route, and nothing
// while config.yaml sets no slack_asks routes. Native commands use synthetic
// session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-slack-route-'));
await fs.mkdir(dir, { recursive: true });

const withRoute = slack => {
  const snapshot = structuredClone(base);
  for (const session of snapshot.sessions) {
    if (slack === undefined) delete session.slack;
    else session.slack = slack;
    session.effort = { name: 'A long effort name that takes the whole row', source: 'user' };
  }
  return snapshot;
};

const label = 'A workspace with a long name #decisions-for-developer-tools';
const cases = [
  ['routed', withRoute({ route: 'dev', label, state: 'ok', error: null }), label],
  ['stopped', withRoute({ route: 'dev', label, state: 'stopped', error: 'slck messages thread did not answer within 30s', also: ['studio'] }), label],
  ['none', withRoute({ route: null, label: null, state: 'none', error: null }), 'None'],
  ['off', withRoute(undefined), null],
];

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) for (const [name, snapshot, shown] of cases) {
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
    await page.locator('.panel-head').waitFor();
    const line = page.locator('.panel-slack');
    if (shown === null) {
      assert.equal(await line.count(), 0, 'no Slack line while no route is set');
    } else {
      assert.equal(await line.locator('.panel-slack-value').textContent(), shown);
      assert.equal(await line.locator('.eyebrow').textContent(), 'Slack');
      const fit = await line.evaluate(el => {
        const box = el.getBoundingClientRect();
        const value = el.querySelector('.panel-slack-value');
        return { inside: [...el.children].every(c => c.getBoundingClientRect().right <= box.right + 1), clipped: value.scrollWidth > value.clientWidth };
      });
      assert.ok(fit.inside, `the Slack line stays inside the panel (${theme}, ${width})`);
      const empty = await line.locator('.panel-slack-value.empty').count();
      assert.equal(empty, name === 'none' ? 1 : 0);
      results.push({ theme, width, name, clipped: fit.clipped });
    }
    if (shown !== null) {
      assert.equal(await line.locator('.panel-slack-value').getAttribute('title'), name === 'none' ? 'No route matches this session' : shown);
      const state = line.locator('.panel-slack-state:not(.also)');
      assert.equal(await state.count(), name === 'stopped' ? 1 : 0);
      const also = line.locator('.panel-slack-state.also');
      assert.equal(await also.count(), name === 'stopped' ? 1 : 0);
      if (name === 'stopped') {
        assert.equal(await state.textContent(), 'stopped');
        assert.match(await state.getAttribute('title'), /twapp slack resume --route dev/);
        assert.equal(await also.textContent(), '+1');
        assert.match(await also.getAttribute('title'), /also matches studio/);
      }
    }
    // The panel's head and the Slack line under it, with some of the panel around them.
    const rows = await page.locator('.panel-head, .panel-slack').evaluateAll(els => {
      const boxes = els.map(e => e.getBoundingClientRect());
      const top = Math.min(...boxes.map(b => b.top)), bottom = Math.max(...boxes.map(b => b.bottom));
      return { x: boxes[0].left, y: Math.max(0, top - 40), width: boxes[0].width, height: bottom - top + 80 };
    });
    await page.screenshot({ path: path.join(dir, `panel-${name}-${theme}-${width}.png`), clip: rows });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
