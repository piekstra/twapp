// Headless UI check of a decision's facts and recommendation on the card
// with what waits on the user: the facts as a table of label and value, the
// recommendation with its reason, and its option marked, in both themes and
// at three sidebar widths, nothing wider than the card.
// Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const fixture = JSON.parse(await fs.readFile(new URL('./fixtures/ask-card.json', import.meta.url), 'utf8'));
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8')).sessions[0];
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-ask-recommend-'));
await fs.mkdir(dir, { recursive: true });

const ago = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();
const decision = {
  id: 'r1',
  kind: 'decision',
  status: 'open',
  created_at: ago(3),
  title: 'Which format launches Mother Hen Counts to Five first?',
  context: 'The proof copy arrived today and passed the print check.',
  options: ['Paperback first', 'Kindle first', 'Both on the same day'],
  facts: [
    { label: 'Paperback', value: '$9.99 list, $2.10 royalty, 5 to 7 days to go live' },
    { label: 'Kindle', value: '$2.99 list, $2.05 royalty (70%), live within 72 hours' },
    { label: 'Proof', value: 'Passed: colours, trim and spine text checked on 2026-12-31' },
    { label: 'Our rule', value: 'Formats of one book launch together, so its reviews pool on one page' },
  ],
  recommendation: { choice: 'Both on the same day', why: 'Our launch rule pools reviews across formats, and the proof has passed, so nothing holds the paperback back.' },
};
const snapshot = {
  selected: fixture.sessions[0].key,
  host_error: null,
  sessions: fixture.sessions.slice(0, 1).map((s) => ({
    ...structuredClone(base),
    ...s,
    session_id: s.key,
    status: { ...base.status, state: s.state, runs: (s.runs ?? []).map((r) => ({ ...r, started_at: ago(4), ended_at: null })) },
    tabs: [{ tab: 'main', title: 'Claude', started: true, alive: true }],
    asks: [decision],
    // The session's route is Brioche's; this decision names Leaping Crane's (`--route`).
    slack: { route: 'brioche', label: 'Brioche #decisions', state: 'ok', error: null, posted: { r1: 'https://example.slack.com/archives/C0TEST/p1' }, labels: { r1: 'Leaping Crane #decisions' } },
  })),
};

const browser = await chromium.launch({ headless: true });

async function open(theme, { width = 1280, height = 820, layout = {}, aside = null } = {}) {
  const page = await browser.newPage({ viewport: { width, height }, colorScheme: theme, deviceScaleFactor: 2 });
  page.setDefaultTimeout(5000);
  await page.route('https://api.github.com/**', (r) => r.abort());
  await page.addInitScript(({ theme, snapshot, screen, layout, aside }) => {
    const getContext = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
      return String(type).startsWith('webgl') ? null : getContext.call(this, type, ...rest);
    };
    localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: 320, switcherCollapsedLanes: [], ...layout }));
    if (aside) localStorage.setItem('twapp-asks-aside', JSON.stringify({ version: 1, ids: aside }));
    window.__THEME = theme;
    window.__snapshot = snapshot;
    window.__closed = [];
    window.__writes = [];
    const listeners = {};
    const callbacks = {};
    let counter = 0;
    const bytes = (text) => Array.from(new TextEncoder().encode(text));
    window.__emit = (event, payload) => (listeners[event] || []).forEach((h) => callbacks[h]?.({ event, id: 0, payload }));
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback: (cb) => { callbacks[++counter] = cb; return counter; },
      unregisterCallback: (id) => { delete callbacks[id]; },
      invoke: async (cmd, args) => {
        if (cmd === 'hub_snapshot') return structuredClone(window.__snapshot);
        if (cmd === 'get_theme_preference') return theme;
        if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
        if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
        if (cmd === 'get_font_family_preference') return 'Menlo, monospace';
        if (cmd === 'plugin:app|version') return '0.0.0';
        if (cmd === 'plugin:event|listen') { (listeners[args.event] ||= []).push(args.handler); return ++counter; }
        if (cmd === 'hub_write') window.__writes.push(args.data);
        if (cmd.startsWith('hub_check_asks')) (window.__checks ||= []).push([cmd, args?.items]);
        if (cmd === 'hub_run_in_session') {
          if (window.__runFails) throw window.__runFails;
          (window.__ranInSession ||= []).push([args.key, args.command]);
          return null;
        }
        if (cmd === 'hub_ask_close') {
          window.__closed.push(args);
          for (const s of window.__snapshot.sessions) s.asks = s.asks.filter((a) => !(s.key === args.key && a.id === args.id));
          setTimeout(() => window.__emit('hub:changed', null), 0);
          return false;
        }
        if (cmd === 'hub_start') {
          const id = Number(JSON.parse(JSON.stringify(args.channel)).split(':')[1]);
          setTimeout(() => {
            callbacks[id]?.({ index: 0, message: { reset: true } });
            const lines = screen.lines.map((l) => l.replaceAll('{', '\x1b[').replaceAll('RULE', '─'.repeat(args.cols)));
            const blank = Math.max(0, args.rows - lines.length);
            callbacks[id]?.({ index: 1, message: bytes('\r\n'.repeat(blank) + lines.join('\r\n') + `\x1b[${screen.promptUp}A\r\x1b[2C`) });
          }, 20);
        }
        return null;
      },
    };
  }, { theme, snapshot, screen: fixture.screen, layout, aside });
  // A dev server just started compiles the page on its first load.
  await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420', { timeout: 30_000 });
  await page.locator('.xterm-rows').first().waitFor();
  return page;
}


async function check(theme, sidebarWidth) {
  const page = await open(theme, { layout: { sidebarWidth } });
  const card = page.locator('.ask-card');
  await card.waitFor();
  const facts = card.locator('.ask-fact');
  assert.equal(await facts.count(), 4);
  assert.equal(await facts.nth(1).locator('dt').innerText(), 'Kindle');
  assert.match(await card.locator('.ask-recommend').innerText(), /★ Recommended: 3\. Both on the same day\s+Our launch rule pools reviews/);
  const marked = card.locator('.ask-option.recommended');
  assert.equal(await marked.count(), 1);
  assert.equal(await marked.textContent(), '★ Both on the same day (recommended)');
  assert.equal(await marked.locator('[aria-hidden="true"]').textContent(), '★ ', 'a screen reader hears "recommended", not the star');
  assert.match(await card.innerText(), /Also in Slack: Leaping Crane #decisions/, 'an item sent to another route names that route');
  const wide = await page.evaluate(() => {
    const out = [];
    const cardBox = document.querySelector('.ask-card').getBoundingClientRect();
    for (const el of document.querySelectorAll('.ask-card .ask-facts, .ask-card .ask-fact dt, .ask-card .ask-fact dd, .ask-card .ask-recommend, .ask-card .ask-option')) {
      const r = el.getBoundingClientRect();
      if (r.right > cardBox.right + 0.5 || el.scrollWidth > el.clientWidth + 1) out.push(el.className || el.tagName);
    }
    return out;
  });
  assert.deepEqual(wide, [], 'nothing is wider than the card');
  const file = path.join(dir, `ask-recommend-${theme}-${sidebarWidth}.png`);
  await card.screenshot({ path: file });
  console.log(file);
  await page.close();
}

for (const [theme, width] of [['light', 340], ['dark', 340], ['light', 260], ['light', 480]]) await check(theme, width);
await browser.close();
console.log('ask recommendation checks passed');
