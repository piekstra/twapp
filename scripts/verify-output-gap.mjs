// Headless checks of a terminal whose output channel loses a message, as a
// failed channel fetch does after the Mac sleeps, and of a lost WebGL context.
// Native commands are synthetic; deliveries carry Tauri's {index, message} shape.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const snapshot = JSON.parse(await fs.readFile(new URL('./fixtures/suspend-wake.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-output-gap-ui-'));
await fs.mkdir(dir, { recursive: true });
// SwiftShader gives the headless browser WebGL, so the context-loss check runs the real renderer.
const browser = await chromium.launch({ headless: true, args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
const results = [];

async function openPage(theme, { webgl }) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: theme });
  await page.route('https://api.github.com/**', r => r.abort());
  await page.addInitScript(({ theme, snapshot, webgl }) => {
    if (!webgl) {
      // Without WebGL the terminal draws with DOM rows, whose text can be read.
      const getContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
        return String(type).startsWith('webgl') ? null : getContext.call(this, type, ...rest);
      };
    }
    window.__starts = [];
    window.__writes = [];
    window.__logs = [];
    window.__relaunches = 0;
    window.__relaunchFails = false;
    window.__listeners = {};
    const callbacks = {};
    let counter = 0;
    const bytes = (text) => Array.from(new TextEncoder().encode(text));
    window.__deliver = (id, index, text) => callbacks[id]?.({ index, message: bytes(text) });
    window.__emit = (event, payload) => (window.__listeners[event] || []).forEach((h) => callbacks[h]?.({ event, id: 0, payload }));
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback: (cb) => { callbacks[++counter] = cb; return counter; },
      unregisterCallback: (id) => { delete callbacks[id]; },
      invoke: async (cmd, args) => {
        if (cmd === 'hub_snapshot') return snapshot;
        if (cmd === 'list_all_sessions') {
          return {
            home_dir: '/work',
            sessions: [{
              session_id: 'g', provider: 'claude', provider_session_id: null, needs_migration: false,
              name: 'Gamma notes', color: 'blue', ticket_key: null, directory: '/work/gamma', claude_cwd: '/work/gamma',
              last_active: null, created: '2026-12-01T00:00:00Z', is_running: false, message_count: null,
              imported: false, forked_from: null,
            }],
          };
        }
        if (cmd === 'hub_open') throw 'its directory is gone';
        if (cmd === 'hub_session_disk') return { running: false, sessions: [] };
        if (cmd === 'hub_outside_agents') return [];
        if (cmd === 'get_theme_preference') return theme;
        if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
        if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
        if (cmd === 'get_ticket') return null;
        if (cmd === 'get_font_family_preference') return 'monospace';
        if (cmd === 'plugin:app|version') return '0.0.0';
        if (cmd === 'plugin:event|listen') {
          (window.__listeners[args.event] ||= []).push(args.handler);
          return ++counter;
        }
        if (cmd === 'plugin:event|unlisten') return null;
        if (cmd === 'hub_write') window.__writes.push(args.data);
        if (cmd === 'hub_log') window.__logs.push(args.message);
        if (cmd === 'relaunch_app') {
          window.__relaunches += 1;
          if (window.__relaunchFails) throw 'Failed to relaunch twapp: Resource temporarily unavailable (os error 35)';
        }
        if (cmd === 'hub_start') {
          // The channel arrives as Tauri passes it to the backend: "__CHANNEL__:<id>".
          const id = Number(JSON.parse(JSON.stringify(args.channel)).split(':')[1]);
          const n = window.__starts.push({ key: args.key, id, rows: args.rows, cols: args.cols });
          // As the backend attaches: a reset mark, then the PTY's recent output.
          setTimeout(() => {
            callbacks[id]?.({ index: 0, message: { reset: true } });
            callbacks[id]?.({ index: 1, message: bytes(`replay ${n} of ${args.key}\r\n`) });
          }, 20);
        }
        return null;
      },
    };
  }, { theme, snapshot, webgl });
  await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
  return page;
}

for (const theme of ['light', 'dark']) {
  const page = await openPage(theme, { webgl: false });
  const screen = () => page.evaluate(() =>
    [...document.querySelectorAll('.xterm-rows')].filter(e => e.offsetParent !== null).map(e => e.innerText).join('\n'));
  const waitScreen = (text) => page.waitForFunction((text) =>
    [...document.querySelectorAll('.xterm-rows')].some(e => e.offsetParent !== null && e.innerText.includes(text)), text);
  const starts = () => page.evaluate(() => window.__starts.slice());
  const deliver = (id, index, text) => page.evaluate(([id, index, text]) => window.__deliver(id, index, text), [id, index, text]);
  const typeKeys = async (keys) => {
    await page.evaluate(() => [...document.querySelectorAll('.xterm-helper-textarea')].find(e => e.closest('.xterm')?.offsetParent !== null)?.focus());
    await page.keyboard.type(keys);
  };

  // On screen: one message never arrives. Later output waits on it, then the
  // terminal attaches again on a new channel and shows the replay.
  await waitScreen('replay 1 of /work/alpha');
  const [alpha] = await starts();
  await deliver(alpha.id, 2, 'before the gap\r\n');
  await deliver(alpha.id, 4, 'after the gap\r\n');
  await deliver(alpha.id, 5, 'and more\r\n');
  await page.waitForTimeout(300);
  assert.match(await screen(), /before the gap/);
  assert.doesNotMatch(await screen(), /after the gap/, 'output after a missing message waits on it');
  await typeKeys('hi');
  await page.waitForTimeout(200);
  assert.deepEqual(await page.evaluate(() => window.__writes), ['h', 'i'], 'keys still go out while output waits');
  await waitScreen('replay 2 of /work/alpha');
  const again = (await starts())[1];
  assert.equal(again.key, '/work/alpha');
  assert.notEqual(again.id, alpha.id, 'the new attach has its own channel');
  assert.deepEqual([again.rows, again.cols], [alpha.rows, alpha.cols], 'and keeps the terminal size');
  assert.deepEqual(await page.evaluate(() => window.__logs),
    ['/work/alpha main: output message 3 never arrived and 2 later ones waited on it; attaching again']);
  await deliver(alpha.id, 3, 'the lost message, late\r\n');
  await deliver(again.id, 2, 'new output\r\n');
  await waitScreen('new output');
  assert.doesNotMatch(await screen(), /the lost message, late|after the gap/, 'the old channel is closed');
  await page.screenshot({ path: path.join(dir, `reattached-${theme}.png`) });

  // Off screen: a gap in a terminal not shown attaches it again too, at its own size.
  await page.locator('.rail-row', { hasText: 'Beta cleanup' }).click();
  await waitScreen('replay 3 of /work/beta');
  await page.locator('.rail-row', { hasText: 'Alpha research' }).click();
  const beta = (await starts())[2];
  await deliver(beta.id, 3, 'beta after its gap\r\n');
  await page.waitForFunction(() => window.__starts.length === 4, null, { timeout: 8000 });
  const betaAgain = (await starts())[3];
  assert.equal(betaAgain.key, '/work/beta');
  assert.deepEqual([betaAgain.rows, betaAgain.cols], [beta.rows, beta.cols], 'an off-screen terminal keeps its size');
  assert.equal((await page.evaluate(() => window.__logs)).length, 2);
  await page.locator('.rail-row', { hasText: 'Beta cleanup' }).click();
  await waitScreen('replay 4 of /work/beta');
  assert.equal((await starts()).length, 4, 'showing it starts nothing more');

  // A terminal that loses another message soon after waits longer before attaching again.
  await page.locator('.rail-row', { hasText: 'Alpha research' }).click();
  await waitScreen('new output');
  await deliver(again.id, 4, 'after a second gap\r\n');
  await page.waitForFunction(() => window.__logs.length === 3, null, { timeout: 8000 });
  assert.match((await page.evaluate(() => window.__logs))[2], /message 3 never arrived .*attaching again in 5 s \(2 in a row\)$/);
  await waitScreen('[Output stopped arriving. Attaching again in 5 s; click or press a key to try now.]');
  await page.screenshot({ path: path.join(dir, `backoff-${theme}.png`) });
  await page.waitForTimeout(2000);
  assert.equal((await starts()).length, 4, 'the second attach waits');
  // Clicking the terminal tries at once.
  await page.locator('.hub-terminal:visible .xterm-screen').click();
  await waitScreen('replay 5 of /work/alpha');
  // So does showing it, after a third lost message.
  const third = (await starts())[4];
  await deliver(third.id, 3, 'after a third gap\r\n');
  await waitScreen('Attaching again in 10 s');
  await page.locator('.rail-row', { hasText: 'Beta cleanup' }).click();
  await page.locator('.rail-row', { hasText: 'Alpha research' }).click();
  await waitScreen('replay 6 of /work/alpha');
  // And so does a key, which still goes to the session.
  const fourth = (await starts())[5];
  await deliver(fourth.id, 3, 'after a fourth gap\r\n');
  await waitScreen('Attaching again in 20 s');
  const writes = (await page.evaluate(() => window.__writes)).length;
  await typeKeys('k');
  await waitScreen('replay 7 of /work/alpha');
  assert.deepEqual((await page.evaluate(() => window.__writes)).slice(writes), ['k']);
  await page.waitForTimeout(4000);
  assert.equal((await starts()).length, 7, 'and the timers they replaced start nothing more');

  // The palette offers a restart of the window.
  await page.locator('.rail-header-actions button[title="Switch or open (⌘K)"]').first().click();
  await page.keyboard.type('restart the window');
  await page.screenshot({ path: path.join(dir, `palette-${theme}.png`) });
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => window.__relaunches === 1);

  // A restart that cannot start the new window says so on screen, from the
  // palette and from the twapp menu (which reports it as an event).
  const banner = page.locator('.opening-banner.error[role="alert"]');
  await page.evaluate(() => { window.__relaunchFails = true; });
  await page.locator('.rail-header-actions button[title="Switch or open (⌘K)"]').first().click();
  await page.keyboard.type('restart the window');
  await page.keyboard.press('Enter');
  await banner.waitFor();
  assert.equal(await banner.innerText(), 'Could not restart the window: Failed to relaunch twapp: Resource temporarily unavailable (os error 35)');
  await page.screenshot({ path: path.join(dir, `restart-failed-${theme}.png`) });
  await page.waitForFunction(() => window.__logs.some((l) => l.startsWith('console.error: restart window:')));
  await banner.waitFor({ state: 'detached', timeout: 10000 });
  await page.evaluate(() => window.__emit('hub:restart-failed', 'Failed to relaunch twapp: from the menu'));
  await banner.waitFor();
  assert.equal(await banner.innerText(), 'Could not restart the window: Failed to relaunch twapp: from the menu');

  // An open that fails meanwhile shows its own banner below it.
  await page.locator('.rail-header-actions button[title="Switch or open (⌘K)"]').first().click();
  await page.keyboard.type('gamma notes');
  await page.keyboard.press('Enter');
  const banners = page.locator('.window-banners .opening-banner.error');
  await page.waitForFunction(() => document.querySelectorAll('.window-banners .opening-banner.error').length === 2);
  assert.deepEqual(await banners.allInnerTexts(), [
    'Could not restart the window: Failed to relaunch twapp: from the menu',
    'Could not open Gamma notes: its directory is gone',
  ]);
  await page.screenshot({ path: path.join(dir, `banners-${theme}.png`) });
  results.push({ theme, starts: (await starts()).length, logs: await page.evaluate(() => window.__logs.length) });
  await page.close();
}

// A lost WebGL context is logged, and the terminal keeps drawing and taking keys.
{
  const page = await openPage('dark', { webgl: true });
  await page.waitForFunction(() => window.__starts.length === 1);
  await page.waitForFunction(() => document.querySelector('.xterm-screen canvas') !== null);
  const [alpha] = await page.evaluate(() => window.__starts.slice());
  const lost = await page.evaluate(() => {
    for (const canvas of document.querySelectorAll('.xterm-screen canvas')) {
      const gl = canvas.getContext('webgl2');
      const ext = gl?.getExtension('WEBGL_lose_context');
      if (ext) { ext.loseContext(); return true; }
    }
    return false;
  });
  assert.equal(lost, true, 'the terminal drew with WebGL');
  await page.waitForFunction(() => window.__logs.some(l => l.includes('lost its WebGL context')), null, { timeout: 10000 });
  await page.evaluate(([id]) => window.__deliver(id, 2, 'drawn after the loss\r\n'), [alpha.id]);
  await page.waitForFunction(() => [...document.querySelectorAll('.xterm-rows')].some(e => e.innerText.includes('drawn after the loss')));
  await page.evaluate(() => document.querySelector('.xterm-helper-textarea')?.focus());
  await page.keyboard.type('ok');
  await page.waitForFunction(() => window.__writes.join('') === 'ok');
  await page.screenshot({ path: path.join(dir, 'webgl-lost-dark.png') });
  results.push({ webglLost: true, logs: await page.evaluate(() => window.__logs) });
  await page.close();
}

await browser.close();
console.log(JSON.stringify({ dir, results }, null, 2));
