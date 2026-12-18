// Headless UI check of the note on what a restart stopped: offered, waking, held for memory and
// done with a failure, its list open, inside the main area at each width.
// Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-restart-note-'));
await fs.mkdir(dir, { recursive: true });

const snapshot = structuredClone(base);
const name = (i) => ['API', 'A session with a rather long name that keeps going', 'Docs', 'Design studio', 'Scheduler'][i];
const sessions = (outcomes) => outcomes.map((outcome, i) => ({
  key: `/work/example-${i}`, name: name(i), outcome,
  error: outcome === 'failed' ? 'this conversation is already open in another terminal (process 4242)' : null,
}));
const cause = 'The Mac restarted at 09:30 on 2030-01-02';
const STEPS = {
  ask: { cause, started: false, settled: false, sessions: sessions(['waiting', 'waiting', 'waiting']) },
  waking: { cause, started: true, settled: false, sessions: sessions(['told', 'woken', 'starting', 'starting', 'waiting']) },
  held: { cause, started: true, settled: false, held: 'waiting for memory: 18% available, the next starts at 25%', sessions: sessions(['told', 'woken', 'waiting', 'waiting', 'waiting']) },
  done: { cause, started: true, settled: true, sessions: sessions(['told', 'woken', 'woken', 'failed', 'told']) },
};
const TEXT = { ask: '3 sessions stopped', waking: 'waking 5 sessions, 2 awake', held: 'waking 5 sessions, 2 awake, waiting for memory: 18% available, the next starts at 25%', done: '4 sessions awake again, 1 not started' };
const BUTTONS = { ask: ['Wake', 'Show', 'Dismiss'], waking: ['Show', 'Dismiss'], held: ['Show', 'Dismiss'], done: ['Try again', 'Show', 'Dismiss'] };

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) for (const step of Object.keys(STEPS)) {
    snapshot.restart = STEPS[step];
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
    await page.route('https://api.github.com/**', r => r.abort());
    await page.addInitScript(({ theme, width, snapshot }) => {
      localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
      window.__THEME = theme;
      window.__calls = [];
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
          if (cmd.startsWith('hub_restart_')) { window.__calls.push(cmd); return true; }
          return null;
        },
      };
    }, { theme, width, snapshot });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
    const note = page.locator('.restart-note');
    await note.waitFor();
    assert.equal(await note.locator('.restart-note-text').textContent(), `${cause}: ${TEXT[step]}`);
    assert.deepEqual(await note.locator('.restart-note-line button').allTextContents(), BUTTONS[step]);
    await note.getByRole('button', { name: 'Show' }).click();
    assert.equal(await note.locator('li').count(), STEPS[step].sessions.length);
    const outside = await page.evaluate(() => {
      const main = document.querySelector('.hub-main').getBoundingClientRect();
      const box = document.querySelector('.restart-note').getBoundingClientRect();
      const over = (r, b) => r.width > 0 && (r.left < b.left - 1 || r.right > b.right + 1);
      return [...document.querySelectorAll('.restart-note *')].filter((e) => over(e.getBoundingClientRect(), box)).map((e) => e.className || e.tagName)
        .concat(over(box, main) ? ['the note leaves the main area'] : []);
    });
    assert.deepEqual(outside, [], `${step}, ${theme}, ${width}`);
    await page.screenshot({ path: path.join(dir, `restart-${step}-${theme}-${width}.png`) });
    if (!['waking', 'held'].includes(step)) await note.getByRole('button', { name: BUTTONS[step][0] }).click();
    await note.getByRole('button', { name: 'Dismiss' }).click();
    assert.deepEqual(await page.evaluate(() => window.__calls), ['waking', 'held'].includes(step) ? ['hub_restart_dismiss'] : ['hub_restart_wake', 'hub_restart_dismiss']);
    results.push({ theme, width, step });
    await page.close();
  }
  await fs.writeFile(path.join(dir, 'results.json'), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ artifacts: dir, checked: results.length }));
} finally {
  await browser.close();
}
