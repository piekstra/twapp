// Headless UI check of the card with what waits on the user: it appears over
// the open session clear of the prompt and the status pill, leaves the
// keyboard in the terminal, ignores clicks for a moment, holds Approve until
// a long command was read to its end, and folds to a count.
// Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const fixture = JSON.parse(await fs.readFile(new URL('./fixtures/ask-card.json', import.meta.url), 'utf8'));
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8')).sessions[0];
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-ask-card-'));
await fs.mkdir(dir, { recursive: true });

const ago = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();
const snapshot = {
  selected: fixture.sessions[0].key,
  host_error: null,
  sessions: fixture.sessions.map((s) => ({
    ...structuredClone(base),
    ...s,
    session_id: s.key,
    status: { ...base.status, state: s.state, runs: (s.runs ?? []).map((r) => ({ ...r, started_at: ago(4), ended_at: null })) },
    tabs: [{ tab: 'main', title: 'Claude', started: true, alive: true }],
    asks: s.asks.map((a) => ({ status: 'open', ...a, created_at: ago(a.minutes), ...(a.kind === 'approval' ? { expires_at: ago(-180) } : {}) })),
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
    // Presses every button the moment a card appears, before any wait of
    // this script could let its second pass.
    window.__early = 0;
    new MutationObserver((_, seen) => {
      const buttons = document.querySelectorAll('.ask-card button');
      if (buttons.length === 0) return;
      seen.disconnect();
      buttons.forEach((b) => { window.__early += 1; b.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail: 1 })); });
    }).observe(document, { childList: true, subtree: true });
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

const box = (page, selector) => page.locator(selector).first().boundingBox();
const apart = (a, b) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;
const change = (page, edit) => page.evaluate((edit) => {
  new Function('snapshot', edit)(window.__snapshot);
  window.__emit('hub:changed', null);
}, edit);
const ids = fixture.sessions.flatMap((s) => s.asks.map((a) => `${s.key}:${a.id}`));

async function check(theme) {
  const page = await open(theme);
  const card = page.locator('.ask-card');
  await card.waitFor();

  // An approval first, with its exact command and directory.
  assert.equal(await card.locator('.ask-card-steps').innerText().then((t) => t.replace(/\s+/g, ' ')), '‹ 1 of 3 ›', 'the action that waits on something and the follow-up are left out');
  const approval = fixture.sessions[1].asks[0];
  assert.equal(await card.locator('.ask-command code').textContent(), approval.command);
  assert.match(await card.innerText(), new RegExp(`Runs in ${approval.cwd}`));

  // A click right away does nothing.
  assert.ok(await page.evaluate(() => window.__early) >= 6, 'Previous, Next, Later, More, Approve and Deny were pressed');
  assert.deepEqual(await page.evaluate(() => window.__closed), [], 'a card that has just appeared ignores clicks');
  assert.equal(await card.count(), 1, 'nor is it put off');

  // The keyboard stays in the terminal, also after a press on the card.
  await page.locator('.xterm').first().click({ position: { x: 40, y: 500 } });
  const typing = () => page.evaluate(() => document.activeElement?.classList.contains('xterm-helper-textarea'));
  assert.equal(await typing(), true);
  await page.waitForTimeout(1100);
  await card.getByRole('button', { name: 'Next' }).click();
  assert.equal(await typing(), true, 'a press on the card leaves the keyboard in the terminal');
  await change(page, `snapshot.sessions[2].asks.push({ id: 'n1', kind: 'decision', title: 'A new one', status: 'open', options: ['Yes', 'No'], created_at: new Date().toISOString() })`);
  await page.waitForFunction(() => document.querySelector('.ask-card-steps')?.textContent.includes('of 4'));
  assert.equal(await typing(), true, 'a new item does not take the keyboard');
  await change(page, `snapshot.sessions[2].asks.pop()`);
  await page.waitForFunction(() => document.querySelector('.ask-card-steps')?.textContent.includes('of 3'));
  await card.getByRole('button', { name: 'Previous' }).click();

  // Clear of the status pill and the prompt, nothing wider than the card.
  await page.waitForTimeout(1100);
  await page.screenshot({ path: path.join(dir, `approval-${theme}.png`) });
  const place = await box(page, '.ask-card');
  assert.ok(apart(place, await box(page, '.run-pill')), 'clear of the status pill');
  const prompt = page.locator('.xterm-rows > div', { hasText: fixture.screen.prompt }).first();
  assert.ok(apart(place, await prompt.boundingBox()), 'clear of the prompt');
  const outside = () => card.evaluate((panel) => {
    const at = panel.getBoundingClientRect();
    return [...panel.querySelectorAll('*')].filter((e) => {
      const r = e.getBoundingClientRect();
      return r.width > 0 && (r.left < at.left - 1 || r.right > at.right + 1);
    }).map((e) => e.className || e.tagName);
  });
  assert.deepEqual(await outside(), []);

  // A decision: its context folds out, and an option answers it.
  await card.getByRole('button', { name: 'Next' }).click();
  await card.locator('.ask-row.ask-decision').waitFor();
  await page.waitForTimeout(1100);
  await page.screenshot({ path: path.join(dir, `decision-${theme}.png`) });
  const context = card.locator('.ask-context');
  const folded = (await context.boundingBox()).height;
  // By keyboard, which stays on the button.
  await card.getByRole('button', { name: 'More' }).focus();
  await page.keyboard.press('Enter');
  await card.getByRole('button', { name: 'Less', expanded: true }).waitFor();
  assert.equal(await page.evaluate(() => document.activeElement?.textContent), 'Less', 'the keyboard stays on the button');
  assert.equal(await context.innerText(), fixture.sessions[2].asks[0].context);
  assert.ok((await context.boundingBox()).height > folded * 2, 'the context started folded to a line');
  assert.deepEqual(await outside(), []);
  await page.screenshot({ path: path.join(dir, `decision-context-${theme}.png`) });
  await card.locator('.ask-option').first().click();
  await page.waitForFunction(() => window.__closed.length === 1);
  const [closed] = await page.evaluate(() => window.__closed);
  assert.deepEqual([closed.key, closed.id, closed.outcome, closed.answer], [fixture.sessions[2].key, 'd1', 'answered', fixture.sessions[2].asks[0].options[0]]);

  // A long command is read to its end before it can be approved.
  const long = Array.from({ length: 40 }, (_, i) => `gh release upload v0.2.0 part-${i + 1}.tar.gz`).join(' && \\\n');
  await change(page, `const a = snapshot.sessions[1].asks[0]; a.command = ${JSON.stringify(long)}; a.updated_at = new Date().toISOString()`);
  await page.waitForTimeout(1100);
  await card.getByRole('button', { name: 'Previous' }).click();
  await page.waitForFunction(() => document.querySelector('.ask-card code')?.textContent.includes('part-40'));
  await page.waitForTimeout(1100);
  const approve = card.getByRole('button', { name: 'Approve' });
  assert.equal(await approve.isDisabled(), true, 'held until the command was read');
  assert.match(await card.innerText(), /Scroll to the end of the command to approve it/);
  await page.screenshot({ path: path.join(dir, `long-command-${theme}.png`) });
  await card.locator('code').evaluate((e) => { e.scrollTop = e.scrollHeight; });
  await page.waitForFunction(() => ![...document.querySelectorAll('.ask-card button')].find((b) => b.textContent === 'Approve').disabled);

  // Answered elsewhere: it leaves at once.
  await change(page, `snapshot.sessions[1].asks = []`);
  await page.waitForFunction(() => document.querySelector('.ask-row.ask-action'));
  // An action can be handed back for the session to do itself.
  await card.getByRole('button', { name: 'Do it for me' }).waitFor();
  await page.waitForFunction(() => ![...document.querySelectorAll('.ask-card button')].find((b) => b.textContent === 'Do it for me').disabled);
  await page.waitForTimeout(1100);
  await page.screenshot({ path: path.join(dir, `action-${theme}.png`) });
  assert.deepEqual(await outside(), []);

  // Its command can be typed into the session's prompt as a ! command, or
  // the card says why not.
  await change(page, `for (const s of snapshot.sessions) for (const a of s.asks) if (a.title === "Answer the Keychain dialog for the display's login") a.command = 'security unlock-keychain login.keychain-db'`);
  const inSession = card.getByRole('button', { name: "Run in session: Answer the Keychain dialog for the display's login" });
  await inSession.waitFor();
  await page.evaluate(() => { window.__runFails = 'the session is working: try again when its turn ends'; });
  await inSession.click();
  await card.getByRole('alert').filter({ hasText: 'the session is working' }).waitFor();
  await page.screenshot({ path: path.join(dir, `action-command-${theme}.png`) });
  assert.deepEqual(await outside(), []);
  await page.evaluate(() => { window.__runFails = null; });
  await inSession.click();
  await page.waitForFunction(() => window.__ranInSession?.length === 1);
  assert.equal((await page.evaluate(() => window.__ranInSession[0]))[1], 'security unlock-keychain login.keychain-db');
  assert.equal(await card.getByRole('alert').count(), 0, 'the reason goes once it is typed in');

  // Later folds it to a count, which stays, and something new opens it.
  await page.waitForTimeout(1100);
  await card.getByRole('button', { name: 'Later' }).click();
  await page.locator('.ask-count').waitFor();
  assert.equal(await page.locator('.ask-count').innerText(), '1 waiting on you');
  await page.screenshot({ path: path.join(dir, `folded-${theme}.png`) });
  await change(page, `snapshot.sessions[2].asks.push({ id: 'n2', kind: 'decision', title: 'A new one', status: 'open', options: ['Yes', 'No'], created_at: new Date().toISOString() })`);
  await card.waitFor();
  assert.match(await card.innerText(), /A new one/);
  await page.waitForTimeout(1100);
  await card.getByRole('button', { name: 'Later' }).click();

  // The shortcut opens it with the keyboard in it; Escape gives it back.
  await page.keyboard.press('Meta+Shift+A');
  await card.waitFor();
  assert.equal(await page.evaluate(() => document.activeElement?.className), 'ask-card');
  await page.keyboard.press('Escape');
  assert.equal(await typing(), true);
  assert.deepEqual((await page.evaluate(() => window.__writes)).filter((w) => typeof w === 'string' && /[aA]/.test(w)), [], 'nothing was typed into the session');

  // Old items and those of a suspended session never pop up; the shortcut
  // opens them when nothing else waits.
  await page.waitForTimeout(1100);
  await change(page, `
    snapshot.sessions[2].asks = [{ id: 'o1', kind: 'decision', title: 'Asked weeks ago', status: 'open', options: ['Yes', 'No'], created_at: new Date(Date.now() - 30 * 86400000).toISOString() }];
    snapshot.sessions[1].status = { ...snapshot.sessions[1].status, state: 'suspended' };
    snapshot.sessions[1].asks = [{ id: 'o2', kind: 'decision', title: 'From a suspended session', status: 'open', options: [], created_at: new Date().toISOString() }]`);
  await page.waitForFunction(() => !document.querySelector('.ask-card, .ask-count'));
  await page.keyboard.press('Meta+Shift+A');
  await card.waitFor();
  assert.match(await card.innerText(), /1 of 2 older/);
  await page.screenshot({ path: path.join(dir, `older-${theme}.png`) });
  await change(page, `snapshot.sessions[0].asks = [{ id: 'n3', kind: 'decision', title: 'A current one', status: 'open', options: ['Yes'], created_at: new Date().toISOString() }]`);
  await card.getByRole('button', { name: 'Close' }).waitFor();
  await page.waitForTimeout(1100);
  await card.getByRole('button', { name: 'Close' }).click();
  await page.waitForFunction(() => document.querySelector('.ask-card')?.textContent.includes('A current one'));
  await page.waitForTimeout(1100);
  await card.getByRole('button', { name: '2 older' }).click();
  await page.waitForFunction(() => document.querySelector('.ask-card')?.textContent.includes('of 2 older'));

  // Check these asks their sessions; the line says how far it is and how it ended.
  await page.waitForTimeout(1100);
  assert.match(await card.innerText(), /Asks 2 sessions, one turn each/);
  await card.getByRole('button', { name: 'Check these' }).click();
  await page.waitForFunction(() => window.__checks?.length === 1);
  assert.deepEqual(await page.evaluate(() => window.__checks[0]), ['hub_check_asks', [{ key: '/work/tool-release', id: 'o2' }, { key: '/work/clock-face', id: 'o1' }].sort((a, b) => a.id.localeCompare(b.id))]);
  const check = { running: true, stopped: false, total: 2, done: 0, current: 'Clock face redesign', hold: null, closed: 0, kept: 0, failed: [] };
  await change(page, `snapshot.ask_check = ${JSON.stringify(check)}`);
  await card.getByText('Checking 1 of 2: Clock face redesign').waitFor();
  assert.equal(await card.getByRole('button', { name: 'Check these' }).count(), 0, 'one check at a time');
  assert.deepEqual(await outside(), []);
  await page.screenshot({ path: path.join(dir, `checking-${theme}.png`) });
  const over = { ...check, running: false, done: 2, current: null, closed: 1, failed: [{ key: '/work/tool-release', name: 'Release the command-line tool', error: 'it waits on a prompt' }] };
  await change(page, `snapshot.ask_check = ${JSON.stringify(over)}; for (const s of snapshot.sessions) s.asks = []`);
  await page.locator('.ask-check-text', { hasText: 'Checked 2 sessions: 1 settled, 1 session did not answer' }).waitFor();
  await page.getByText('Release the command-line tool: it waits on a prompt').waitFor();
  assert.equal(await card.count(), 1, 'the result shows with nothing left to answer');
  await page.screenshot({ path: path.join(dir, `checked-${theme}.png`) });
  await page.getByRole('button', { name: 'Close the result' }).click();
  assert.equal(await page.evaluate(() => window.__checks.at(-1)[0]), 'hub_check_asks_dismiss');
  await page.close();
}

async function layouts(theme) {
  // Narrow terminals, other sidebars, and everything put off from before.
  for (const [name, options] of Object.entries({
    narrow: { width: 900, height: 600, layout: { sidebarWidth: 480 } },
    split: { layout: { mode: 'split' } },
    thin: { layout: { sidebarThin: true } },
  })) {
    const page = await open(theme, options);
    await page.locator('.ask-card').waitFor();
    const place = await box(page, '.ask-card');
    const host = await box(page, '.hub-terminal-stack');
    assert.ok(place.x >= host.x && place.y >= host.y && place.x + place.width <= host.x + host.width && place.y + place.height <= host.y + host.height, `inside the terminal (${name})`);
    await page.screenshot({ path: path.join(dir, `layout-${name}-${theme}.png`) });
    await page.close();
  }
  const page = await open(theme, { aside: ids });
  await page.locator('.ask-count').waitFor();
  assert.equal(await page.locator('.ask-card').count(), 0, 'what was put off stays folded after a restart');
  await page.close();
}

export { open, browser, dir };
if (!process.env.TWAPP_ASK_CARD_LIB) {
  try {
    await Promise.all(['light', 'dark'].flatMap((theme) => [check(theme), layouts(theme)]));
    console.log(JSON.stringify({ artifacts: dir, checked: 4 }));
  } finally {
    await browser.close();
  }
}
