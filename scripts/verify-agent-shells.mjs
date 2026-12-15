// Headless UI check of the commands an agent runs: the status pill over the
// terminal (collapsed, opened, closed by Escape and by a click outside), the
// Running section in the session panel, and the count on each session's row,
// in both themes at three sidebar widths, plus the stages, actions and links
// of programs that report in a status feed. Native commands use synthetic
// session data; the clock is fixed.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/suspend-wake.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-agent-shells-'));
await fs.mkdir(dir, { recursive: true });

// A fixed clock, so times of day render the same on every run.
const NOW = Date.parse('2030-01-02T09:30:00Z');
const ago = (secs) => new Date(NOW - secs * 1000).toISOString();
const run = (over) => ({
  id: 'toolu', task_id: null, kind: 'shell', description: null, command: 'true', background: false,
  started_at: ago(60), ended_at: null, state: 'running', exit_code: null, output_path: null, last_event: null, ...over,
});
const tasks = '/private/tmp/claude-501/-work-alpha/alpha-id/tasks';
// In the order the backend lists them: running newest first, then ended.
const busy = [
  run({ id: 'toolu_tests', description: 'Run the Rust tests', command: 'cargo test --manifest-path src-tauri/Cargo.toml', started_at: ago(40) }),
  run({
    id: 'toolu_monitor', task_id: 'bmon003', kind: 'monitor', background: true, started_at: ago(180),
    description: 'Watch the apply', command: 'gh run watch 9123 --exit-status',
    last_event: '15:09:12Z apply in_progress: 3 of 5 tasks run 10.0.515',
  }),
  run({
    id: 'toolu_watch', task_id: 'bwatch001', background: true, started_at: ago(372),
    description: 'Watch the production release of the accounts service until it serves and its error check is clean',
    command: 'deployctl watch rel_20261214T150203Z_11f72f --timeout 45m', output_path: `${tasks}/bwatch001.output`,
  }),
  run({
    id: 'toolu_ci', task_id: 'bci002', background: true, started_at: ago(260), ended_at: ago(60), state: 'failed', exit_code: 1,
    description: 'Wait for CI on PR 995', command: 'gh pr checks 995 --watch --fail-fast', output_path: `${tasks}/bci002.output`,
  }),
  run({
    id: 'toolu_build', task_id: 'bbuild', background: true, started_at: ago(1500), ended_at: ago(1200), state: 'done', exit_code: 0,
    description: 'Build the release bundle', command: 'npm run tauri build -- --bundles app',
  }),
];
const outputs = {
  toolu_watch: 'Waiting for the version to serve...',
  toolu_ci: 'lint\tfail\t2m14s\thttps://github.com/example/repo/actions/runs/37941472805/job/113856659460',
};

function snapshotWith(alphaRuns, betaRuns) {
  const snapshot = structuredClone(base);
  const alpha = snapshot.sessions.find((s) => s.key === '/work/alpha');
  const beta = snapshot.sessions.find((s) => s.key !== '/work/alpha');
  alpha.status.state = 'working';
  alpha.status.runs = alphaRuns;
  beta.status.runs = betaRuns;
  snapshot.selected = '/work/alpha';
  return snapshot;
}

/** Elements inside `root` that reach past its edges. */
async function overflowing(page, selector) {
  return page.evaluate((selector) => {
    const out = [];
    for (const root of document.querySelectorAll(selector)) {
      const box = root.getBoundingClientRect();
      for (const el of root.querySelectorAll('*')) {
        const r = el.getBoundingClientRect();
        if (r.width === 0) continue;
        if (r.right > box.right + 0.5 || r.left < box.left - 0.5) out.push(`${el.className || el.tagName} in ${selector}`);
      }
    }
    return out;
  }, selector);
}

async function open(browser, theme, width, snapshot, runsOpen = true) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, colorScheme: theme, locale: 'en-US', timezoneId: 'UTC' });
  await page.clock.setFixedTime(NOW);
  await page.route('https://api.github.com/**', (r) => r.abort());
  await page.addInitScript(({ theme, width, snapshot, outputs, runsOpen }) => {
    if (runsOpen && localStorage.getItem('twapp-runs-open') === null) localStorage.setItem('twapp-runs-open', '1');
    localStorage.setItem('twapp-layout', JSON.stringify({ mode: 'right', sidebarWidth: width, switcherCollapsedLanes: [] }));
    window.__THEME = theme;
    window.__outputReads = 0;
    window.__copied = [];
    window.__opened = [];
    const getContext = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
      return String(type).startsWith('webgl') ? null : getContext.call(this, type, ...rest);
    };
    let counter = 0;
    const callbacks = {};
    const listeners = {};
    // A run ends: the window hears that sessions changed and reads them again.
    const changed = () => {
      for (const handler of listeners['hub:changed'] ?? []) callbacks[handler]?.({ event: 'hub:changed', id: handler, payload: null });
    };
    window.__endRun = (id, state, code) => {
      const run = snapshot.sessions.find((s) => s.key === '/work/alpha').status.runs.find((r) => r.id === id);
      Object.assign(run, { state, exit_code: code, ended_at: new Date().toISOString() });
      changed();
    };
    // Every run ended long ago: the pill has nothing left to show.
    window.__ageOut = () => {
      const long = new Date(Date.now() - 20 * 60_000).toISOString();
      for (const run of snapshot.sessions.find((s) => s.key === '/work/alpha').status.runs) {
        Object.assign(run, { state: run.state === 'running' ? 'done' : run.state, ended_at: long });
      }
      changed();
    };
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback: (cb) => {
        callbacks[++counter] = cb;
        return counter;
      },
      unregisterCallback: () => {},
      invoke: async (cmd, args) => {
        if (cmd === 'hub_snapshot') return structuredClone(snapshot);
        if (cmd === 'hub_session_disk') return { running: false, sessions: [] };
        if (cmd === 'hub_outside_agents') return [];
        if (cmd === 'get_theme_preference') return theme;
        if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
        if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
        if (cmd === 'get_ticket') return null;
        if (cmd === 'get_font_family_preference') return 'monospace';
        if (cmd === 'plugin:app|version') return '0.0.0';
        if (cmd === 'plugin:event|listen') {
          (listeners[args.event] ??= []).push(args.handler);
          return ++counter;
        }
        if (cmd === 'hub_copy_text') {
          window.__copied.push(args.text);
          return null;
        }
        if (cmd === 'plugin:opener|open_url') {
          window.__opened.push(args.url);
          return null;
        }
        if (cmd === 'hub_run_outputs') {
          window.__outputReads += 1;
          return args.key === '/work/alpha' ? outputs : {};
        }
        return null;
      },
    };
  }, { theme, width, snapshot, outputs, runsOpen });
  await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1437');
  return page;
}

const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const betaRuns = [run({ id: 'toolu_dev', background: true, description: 'Start the dev server', command: 'npm run dev', started_at: ago(900) })];
    const page = await open(browser, theme, width, snapshotWith(busy, betaRuns));
    const pill = page.locator('.run-pill');
    await pill.waitFor();

    // Collapsed: the newest running command leads, the rest are counted.
    assert.equal(await pill.locator('.run-pill-label').innerText(), 'Run the Rust tests');
    assert.equal(await pill.locator('.run-pill-more').innerText(), '+2');
    // Its line and the rows' rings stay still; only the dot pulses.
    await pill.locator('.run-pill-bar.running').waitFor();
    const moving = await page.evaluate(() => document.getAnimations()
      .filter((a) => a.effect?.target?.closest('.run-pill-bar, .rail-runs')).map((a) => a.animationName));
    assert.deepEqual(moving, [], `moves beside the terminal: ${moving.join(', ')}`);
    // A screen reader hears the state and what the count means.
    await page.getByRole('button', { name: /^Run the Rust tests, running now, 2 more, \d+s$/ }).waitFor();

    // Each session's row counts what its agent runs now.
    const chip = (name) => page.locator('.rail-row', { hasText: name }).locator('.rail-runs').textContent();
    assert.equal(await chip('Alpha research'), '2 running');
    assert.equal(await page.locator('.rail-row', { hasText: 'Alpha research' }).locator('.rail-watching').textContent(), '1 watching');
    assert.equal(await page.locator('.rail-row', { hasText: 'Beta' }).locator('.rail-watching').count(), 0);
    assert.equal(await chip('Beta'), '1 running');

    // The panel lists every run, running first, with what each last said.
    const card = page.locator('.runs-card');
    await card.waitFor();
    assert.equal(await card.locator('.runs-count').innerText(), '2');
    assert.deepEqual(await card.locator('.run-label').allInnerTexts(), [
      'Run the Rust tests',
      'Watch the production release of the accounts service until it serves and its error check is clean',
    ], 'Running holds only what runs now');
    // What watches and what ended each have a folded line of their own.
    const others = page.locator('.runs-quiet');
    assert.deepEqual(await others.locator('.watchers-names').allInnerTexts(), ['Watching 1: apply', 'Ended lately 2, 1 failed']);
    assert.equal(await others.locator('.run-row').count(), 0);
    await page.screenshot({ path: path.join(dir, `folded-lines-${theme}-${width}.png`) });
    await others.locator('.watchers-head').nth(1).click();
    await others.locator('.watchers-head').nth(0).click();
    assert.deepEqual(await others.locator('.run-label').allInnerTexts(), ['Watch the apply', 'Wait for CI on PR 995', 'Build the release bundle']);
    await page.waitForFunction(() => document.querySelector('.runs-card')?.textContent.includes('Waiting for the version to serve'));
    assert.ok((await others.innerText()).includes('exit 1'), 'a failed run shows its exit code');
    assert.ok((await others.innerText()).includes('3 of 5 tasks'), "a monitor shows its latest event");
    await page.locator('.session-panel').screenshot({ path: path.join(dir, `panel-${theme}-${width}.png`) });
    await page.screenshot({ path: path.join(dir, `window-${theme}-${width}.png`) });

    // Opened, the pill lists what it holds: running ones and the fresh failure.
    await pill.locator('.run-pill-head').click();
    const list = pill.locator('.run-pill-card');
    await list.waitFor();
    assert.equal(await list.locator('.run-row').count(), 3, 'an ended run older than a few minutes stays out of the pill');
    assert.equal(await list.locator('.watchers-names').innerText(), 'Watching 1: apply', 'watchers fold here as in the panel');
    await page.screenshot({ path: path.join(dir, `pill-open-${theme}-${width}.png`), clip: { x: 0, y: 0, width: 1280 - width + 40, height: 420 } });

    const wide = [...await overflowing(page, '.run-pill'), ...await overflowing(page, '.runs-card'), ...await overflowing(page, '.runs-quiet'), ...await overflowing(page, '.rail-row')];
    assert.deepEqual(wide, [], `elements wider than their container: ${wide.join(', ')}`);

    // Escape on the pill closes it and gives the keyboard back to the
    // terminal; a click elsewhere closes it too.
    await page.keyboard.press('Escape');
    await list.waitFor({ state: 'detached' });
    await page.waitForFunction(() => document.activeElement?.closest('.hub-terminal-host'));
    await pill.locator('.run-pill-head').click();
    await list.waitFor();
    await page.mouse.click(200, 600);
    await list.waitFor({ state: 'detached' });
    await page.screenshot({ path: path.join(dir, `pill-${theme}-${width}.png`), clip: { x: 0, y: 0, width: 1280 - width + 40, height: 200 } });

    // A run that ends is said once, politely, to a screen reader.
    await page.evaluate(() => window.__endRun('toolu_tests', 'failed', 2));
    await page.waitForFunction(() =>
      [...document.querySelectorAll('[role=status]')].some((el) => el.textContent === 'Run the Rust tests: exit 2'));

    // A pill that goes away while it has the keyboard gives it to the terminal.
    await pill.locator('.run-pill-head').focus();
    await page.evaluate(() => window.__ageOut());
    await pill.waitFor({ state: 'detached' });
    await page.waitForFunction(() => document.activeElement?.closest('.hub-terminal-host'));
    results.push(`${theme} ${width}: ok`);
    await page.close();
  }

  // Only watchers: a small eye with their number, which opens into them; the
  // panel folds them into one line, and one that ends well leaves quietly.
  const watching = [
    run({ id: 'toolu_comments', background: true, started_at: ago(3900), description: 'Wait for the next social media comment', command: 'python3 -I tools/community/social.py next' }),
    run({ id: 'toolu_prs', background: true, started_at: ago(3 * 86400), description: 'Watch for pull requests that need a review', command: 'bash watch-prs.sh' }),
  ];
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await open(browser, theme, width, snapshotWith(watching, [busy[0], watching[0]]));
    const pill = page.locator('.run-pill');
    await page.getByRole('button', { name: '2 watching', exact: true }).waitFor();
    const box = await pill.boundingBox();
    assert.ok(box.width < 50 && box.height >= 24 && box.height < 28, `the eye stays small: ${box.width} by ${box.height}`);
    const card = page.locator('.runs-quiet');
    await card.waitFor();
    assert.equal(await page.locator('.runs-card').count(), 0, 'nothing runs, so there is no Running section');
    assert.equal(await card.locator('.watchers-names').innerText(), 'Watching 2: social media comment, pull requests that need a review');
    assert.equal(await card.locator('.run-row').count(), 0);
    await page.screenshot({ path: path.join(dir, `watching-${theme}-${width}.png`) });
    await card.locator('.watchers-head').click();
    await pill.locator('.run-pill-head').click();
    await pill.locator('.run-row').first().waitFor();
    const times = await pill.locator('.run-meta').allInnerTexts();
    assert.deepEqual(times.map((t) => t.replace(/\s/g, ' ')), ['since 8:25 AM', 'since Dec 30, 9:30 AM']);
    const wide = [...await overflowing(page, '.run-pill'), ...await overflowing(page, '.runs-card'), ...await overflowing(page, '.runs-quiet'), ...await overflowing(page, '.rail-row')];
    assert.deepEqual(wide, [], `elements wider than their container: ${wide.join(', ')}`);
    await page.screenshot({ path: path.join(dir, `watching-open-${theme}-${width}.png`) });
    await page.keyboard.press('Escape');
    await page.evaluate(() => window.__endRun('toolu_comments', 'done', 0));
    await page.getByRole('button', { name: '1 watching', exact: true }).waitFor();
    assert.equal(await page.locator('[role=status]', { hasText: 'social media comment' }).count(), 0, 'not announced');
    await page.evaluate(() => window.__endRun('toolu_prs', 'failed', 1));
    await page.waitForFunction(() => document.querySelector('.run-pill.tone-error .run-pill-label')?.textContent === 'Watch for pull requests that need a review');
    results.push(`watching ${theme} ${width}: ok`);
    await page.close();
  }

  // Nothing running and nothing ended lately: no pill, no count, and the
  // panel still lists what ended in the last half hour.
  const quiet = await open(browser, 'light', 340, snapshotWith([busy[4]], []));
  await quiet.locator('.runs-quiet').waitFor();
  assert.equal(await quiet.locator('.runs-card').count(), 0);
  assert.equal(await quiet.locator('.run-pill').count(), 0);
  assert.equal(await quiet.locator('.rail-runs').count(), 0);
  assert.equal(await quiet.locator('.runs-quiet .watchers-names').innerText(), 'Ended lately 1');
  await quiet.waitForTimeout(500);
  assert.equal(await quiet.evaluate(() => window.__outputReads), 0, 'nothing with an output file, nothing read');
  results.push('quiet: ok');
  await quiet.close();

  // Programs in a shell tab that report over OSC 7501: one waits on the
  // user, one says how far it is.
  const programs = [
    run({ id: 'tab-1:mup', kind: 'program', description: 'mup doctor', command: 'mup', started_at: ago(30), last_event: 'Run 3 fixes?', waiting: 'permission' }),
    run({ id: 'tab-2:deploy', kind: 'program', description: 'Release api to production', command: 'shipit', started_at: ago(400), last_event: '3 of 5 tasks run 2.4.1', progress: 60 }),
  ];
  for (const theme of ['light', 'dark']) {
    const page = await open(browser, theme, 340, snapshotWith(programs, []));
    const card = page.locator('.runs-card');
    await card.waitFor();
    const rows = card.locator('.run-row');
    assert.equal(await rows.count(), 2);
    const waiting = rows.filter({ hasText: 'mup doctor' });
    assert.ok((await waiting.getAttribute('class')).includes('tone-waiting'), 'a waiting program takes the approval tone');
    assert.ok((await waiting.innerText()).includes('waits on your approval'), await waiting.innerText());
    assert.ok((await waiting.innerText()).includes('shell tab'));
    assert.ok((await waiting.innerText()).includes('Run 3 fixes?'));
    assert.ok((await rows.filter({ hasText: 'Release api' }).innerText()).includes('60%'));
    const wide = [...await overflowing(page, '.run-pill'), ...await overflowing(page, '.runs-card'), ...await overflowing(page, '.runs-quiet')];
    assert.deepEqual(wide, [], `elements wider than their container: ${wide.join(', ')}`);
    await page.locator('.run-pill .run-pill-head').click();
    await page.locator('.run-pill-card').waitFor();
    // A screen reader hears that a program waits on the user.
    await page.waitForFunction(() =>
      [...document.querySelectorAll('[role=status]')].some((el) => el.textContent === 'mup doctor: waits on your approval'));
    // A lead that waits on the user says so in the head, and its line is not a running one.
    assert.equal(await page.locator('.run-pill-time').innerText(), 'waits on your approval');
    assert.equal(await page.locator('.run-pill-bar.running').count(), 0);
    // The pill's own tone colors its head, not every row it lists.
    const metaColor = (name) => page.locator('.run-pill-card .run-row', { hasText: name }).locator('.run-meta').evaluate((el) => getComputedStyle(el).color);
    assert.notEqual(await metaColor('Release api'), await metaColor('mup doctor'), 'a working row keeps its own color under a waiting lead');
    await page.screenshot({ path: path.join(dir, `programs-${theme}.png`) });
    results.push(`programs ${theme}: ok`);
    await page.close();
  }

  // Programs an agent ran that report in a status feed: a release on the
  // background call that ran it, with its stages, the gate's approval
  // command, a link, a warning and the build it started; and two feed runs
  // no call is known to have started, one lost and one ended.
  const rec = (over) => ({ id: null, title: null, state: 'working', kind: null, progress: null, msg: null, ...over });
  const detail = (over) => ({
    run: 'r', app: 'shipit', version: null, title: null, condition: 'running', root: null, records: [], links: [], actions: [], notes: [], end: null, children: [], ...over,
  });
  const release = detail({
    run: '20261214T150203Z-shipit-48211-a1b2', version: '1.42.0', title: 'release api 2.4.1 to production',
    root: rec({ title: 'release api 2.4.1', progress: 40, msg: 'Waiting on the gate' }),
    records: [
      rec({ id: 'api', title: 'api' }),
      rec({ id: 'api/run', title: 'Run', state: 'done', msg: 'Workflow 9123 started' }),
      rec({ id: 'api/gate', title: 'Gate', state: 'blocked', kind: 'permission', msg: 'Apply waits on environment protection rules for the production environment' }),
      rec({ id: 'api/infra', title: 'Infra', progress: 60, msg: 'Applying 3 of 5 tasks' }),
    ],
    links: [{ record: 'api/run', rel: 'run', label: 'Deploy workflow run', url: 'https://ci.example.com/runs/9123' }],
    actions: [{ record: 'api/gate', label: 'Approve the production apply', command: 'shipit approve 11f72f --environment production --reason "release api 2.4.1"', url: null }],
    notes: [{ record: 'api', level: 'warn', msg: 'Production carries little traffic before 9am' }],
    children: [detail({ run: 'c', app: 'buildit', title: 'build the api image', root: rec({ progress: 60, msg: 'Pushing layers' }) })],
  });
  const feeds = [
    run({
      id: 'toolu_release', task_id: 'brel', background: true, started_at: ago(300), description: 'Release api to production',
      command: 'shipit release api 2.4.1 --env production', output_path: `${tasks}/brel.output`,
      waiting: 'permission', progress: 40, last_event: 'Gate: Apply waits on environment protection rules for the production environment', feed: release,
    }),
    run({
      id: 'feed:lost', kind: 'feed', description: 'release jobs 1.0.4 to production', command: 'shipit 1.42.0', started_at: ago(900), ended_at: ago(600), state: 'stopped',
      feed: detail({ condition: 'lost', title: 'release jobs 1.0.4 to production', records: [rec({ id: 'jobs/run', title: 'Run', state: 'done', msg: 'Workflow 9120 started' })] }),
    }),
    run({
      id: 'feed:ended', kind: 'feed', description: 'release web 7.0.2 to staging', command: 'shipit 1.42.0', started_at: ago(1200), ended_at: ago(900), state: 'done', exit_code: 0,
      last_event: 'web serves 7.0.2 in staging',
      feed: detail({ condition: 'ended', records: [rec({ id: 'web/run', title: 'Run', state: 'done' }), rec({ id: 'web/check', title: 'Check', state: 'error', msg: 'Error rate above baseline' })], end: { state: 'done', kind: null, exit: 0, msg: 'web serves 7.0.2 in staging' } }),
    }),
  ];
  // Commands that sleep until a clock time are watched, named by the time.
  {
    const at = new Date(Date.now() + 20 * 60_000);
    const hhmm = at.toISOString().slice(11, 16).replace(':', '');
    const sleeps = at.getUTCDate() === new Date().getUTCDate() ? `until [ "$(date -u +%H%M)" -ge ${hhmm} ]; do sleep 20; done; ./check`
      : `until [ "$(date +%s)" -ge ${Math.floor(at / 1000)} ]; do sleep 20; done; ./check`;
    const page = await open(browser, 'light', 340, snapshotWith([
      run({ id: 'w1', background: true, description: null, started_at: ago(60), command: sleeps }),
    ], []));
    const time = await page.evaluate((t) => new Date(t).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }), Math.floor(at / 60_000) * 60_000);
    await page.locator('.run-pill.watching').waitFor();
    assert.equal(await page.locator('.run-pill-bar').count(), 0);
    assert.ok((await page.locator('.watchers-head').innerText()).includes(`until ${time}`), await page.locator('.watchers-head').innerText());
    await page.locator('.run-pill-head').click();
    const row = page.locator('.run-pill .run-row');
    assert.equal(await row.locator('.run-label').innerText(), `Wait until ${time}`);
    assert.ok((await row.locator('.run-command').innerText()).startsWith('until ['));
    await page.waitForTimeout(400);
    await page.locator('.run-pill').screenshot({ path: path.join(dir, 'clock-wait.png') });
    results.push('clock wait: ok');
    await page.close();
  }
  // Without a description a command is named by what it does, not where.
  {
    const command = 'cd /private/tmp/agent/s/230556/scratchpad; S=$(git -C api rev-parse HEAD); (cr review https://github.com/example/api/pull/748 --rerun > cr.log 2>&1; echo done)';
    const page = await open(browser, 'light', 340, snapshotWith([
      run({ id: 'c1', background: true, description: null, started_at: ago(757), command, last_event: 'version 2.4.1' }),
      run({ id: 'c2', background: true, description: null, started_at: ago(1153), command: 'cd /private/tmp/agent/s/230556/scratchpad && ./release api 2.4.1', last_event: 'staging | api' }),
    ], []));
    await page.locator('.run-pill-head').click();
    const labels = page.locator('.run-pill .run-row .run-label');
    assert.ok((await labels.nth(0).innerText()).startsWith('cr review api#748'), await labels.nth(0).innerText());
    assert.equal(await labels.nth(0).getAttribute('title'), command);
    assert.equal(await labels.nth(1).innerText(), './release api 2.4.1');
    assert.equal(await page.locator('.run-pill .run-command').count(), 0);
    await page.waitForTimeout(400);
    await page.locator('.run-pill').screenshot({ path: path.join(dir, 'command-labels.png') });
    results.push('command labels: ok');
    await page.close();
  }

  // A run that says how far it is fills the pill's bar.
  for (const theme of ['light', 'dark']) {
    const page = await open(browser, theme, 340, snapshotWith([run({
      id: 'toolu_backfill', task_id: 'bfill', background: true, started_at: ago(3064), description: 'Backfill orders in staging', command: 'twapp progress "Backfill orders" -- ./backfill',
      progress: 38, last_event: '8,500 of 22,303 orders',
    })], []));
    const bar = page.locator('.run-pill-bar');
    await page.locator('.run-pill-bar.filling').waitFor();
    assert.equal(await page.locator('.run-pill-bar.running').count(), 0);
    assert.match(await page.locator('.run-pill-time').innerText(), /^38% · 51m/);
    await page.waitForTimeout(500);
    const share = await bar.evaluate((el) => el.firstElementChild.getBoundingClientRect().width / el.getBoundingClientRect().width);
    assert.ok(Math.abs(share - 0.38) < 0.01, `filled ${share}`);
    await page.locator('.run-pill').screenshot({ path: path.join(dir, `progress-${theme}.png`) });
    results.push(`progress ${theme}: ok`);
    await page.close();
  }

  // The section starts folded to its count, and keeps what the user chose.
  {
    const page = await open(browser, 'dark', 340, snapshotWith(feeds, []), false);
    const head = page.locator('.runs-head');
    await head.waitFor();
    assert.equal(await head.getAttribute('aria-expanded'), 'false');
    assert.equal(await page.locator('.runs-card .run-row').count(), 0);
    assert.equal(await page.locator('.runs-count').innerText(), '1');
    await head.click();
    await page.locator('.runs-card .run-row').first().waitFor();
    await page.reload();
    await page.locator('.runs-card .run-row').first().waitFor();
    await head.click();
    await page.reload();
    await head.waitFor();
    assert.equal(await page.locator('.runs-card .run-row').count(), 0);
    await page.locator('.session-panel').screenshot({ path: path.join(dir, 'running-folded.png') });
    results.push('folded: ok');
    await page.close();
  }
  for (const theme of ['light', 'dark']) for (const width of [260, 340, 480]) {
    const page = await open(browser, theme, width, snapshotWith(feeds, []));
    const card = page.locator('.runs-card');
    await card.waitFor();
    const row = card.locator('.run-row', { hasText: 'Release api to production' });
    // Each stage's state is spoken before its label.
    assert.deepEqual(await row.locator('.feed-stage-label').allTextContents(), [
      'working: api', 'done: Run', 'waits on your approval: Gate', 'working: Infra', 'working: build the api image',
    ], 'stages in order, the started build last');
    assert.ok((await row.locator('.feed-stage', { hasText: 'Gate' }).getAttribute('class')).includes('tone-waiting'));
    assert.ok((await row.locator('.feed-stage', { hasText: 'Infra' }).innerText()).includes('60%'));
    assert.equal(await row.locator('.feed-head .run-kind').innerText(), 'shipit 1.42.0');
    assert.ok((await row.innerText()).includes('waits on your approval'), 'the row says what it waits on');
    assert.ok((await row.innerText()).includes('Production carries little traffic before 9am'));
    // What the gate waits on and the warning wrap rather than being cut off.
    for (const el of [row.locator('.feed-stage', { hasText: 'Gate' }).locator('.feed-stage-msg'), row.locator('.feed-note-msg')]) {
      const [white, clipped] = await el.evaluate((e) => [getComputedStyle(e).whiteSpace, e.scrollWidth > e.clientWidth + 1]);
      assert.equal(white, 'normal');
      assert.equal(clipped, false, await el.innerText());
    }
    // Nothing is run or opened until the user clicks, and Copy copies the
    // command exactly.
    assert.deepEqual(await page.evaluate(() => [window.__copied, window.__opened]), [[], []]);
    const copy = row.getByRole('button', { name: 'Copy command: Approve the production apply' });
    assert.equal(await copy.getAttribute('type'), 'button');
    await copy.click();
    // The button keeps its name; a polite status region says it worked.
    await row.getByRole('status').filter({ hasText: 'Copied' }).waitFor({ state: 'attached' });
    assert.equal(await copy.innerText(), 'Copied');
    assert.deepEqual(await page.evaluate(() => window.__copied), ['shipit approve 11f72f --environment production --reason "release api 2.4.1"']);
    assert.deepEqual(await page.evaluate(() => window.__opened), []);
    assert.equal(await row.locator('.feed-link-host').first().innerText(), 'ci.example.com');
    await row.getByRole('link', { name: 'Deploy workflow run' }).click();
    assert.deepEqual(await page.evaluate(() => window.__opened), ['https://ci.example.com/runs/9123']);
    const others = page.locator('.runs-quiet');
    await others.locator('.watchers-head').click();
    const lost = others.locator('.run-row', { hasText: 'release jobs' });
    assert.ok((await lost.innerText()).includes('stopped without reporting how it ended'));
    assert.ok((await lost.innerText()).includes('status feed'));
    const ended = others.locator('.run-row', { hasText: 'release web' });
    assert.ok((await ended.locator('.feed-stage', { hasText: 'Check' }).getAttribute('class')).includes('tone-error'));
    // The pill lists the runs without their feeds.
    await page.locator('.run-pill .run-pill-head').click();
    await page.locator('.run-pill-card').waitFor();
    assert.equal(await page.locator('.run-pill-card .feed').count(), 0);
    assert.equal(await page.locator('.run-pill-time').innerText(), 'waits on your approval');
    await page.mouse.click(200, 600);
    const wide = [...await overflowing(page, '.runs-card'), ...await overflowing(page, '.runs-quiet'), ...await overflowing(page, '.run-pill')];
    assert.deepEqual(wide, [], `elements wider than their container: ${wide.join(', ')}`);
    await page.locator('.session-panel').screenshot({ path: path.join(dir, `feeds-${theme}-${width}.png`) });
    // The gate's action is also under For you: counted in the panel and the
    // rail, and listed in full in the details with who asks and why.
    const line = page.locator('.panel-row', { hasText: 'For you' });
    assert.ok((await line.innerText()).includes('1 waiting program'), await line.innerText());
    assert.ok((await page.locator('.rail-asks').allInnerTexts()).includes('shipit 1.42.0 waits: Approve the production apply'));
    await line.click();
    const wait = page.locator('.ask-wait');
    await wait.waitFor();
    for (const text of ['Approve the production apply', 'Asked by shipit 1.42.0: release api 2.4.1 to production', 'Apply waits on environment protection rules']) {
      assert.ok((await wait.innerText()).includes(text), text);
    }
    await wait.getByRole('button', { name: 'Copy command: Approve the production apply' }).click();
    assert.equal((await page.evaluate(() => window.__copied)).at(-1), 'shipit approve 11f72f --environment production --reason "release api 2.4.1"');
    assert.deepEqual(await overflowing(page, '.ask-wait'), []);
    if (width === 340) await page.screenshot({ path: path.join(dir, `foryou-${theme}.png`) });
    if (width === 340) {
      // The overview counts it while folded and lists it with its session.
      await page.keyboard.press('Escape');
      await page.keyboard.press('Meta+0');
      const fold = page.locator('.overview-fold', { hasText: 'For you' });
      await fold.waitFor();
      assert.equal(await fold.locator('.ask-badge').textContent(), '1 waiting program');
      await fold.click();
      const listed = page.locator('.overview-waiting .ask-wait');
      assert.ok((await listed.innerText()).includes('Alpha research'));
      await listed.getByRole('button', { name: 'Run in a shell tab: Approve the production apply' }).waitFor();
      await page.screenshot({ path: path.join(dir, `foryou-overview-${theme}.png`) });
    }
    results.push(`feeds ${theme} ${width}: ok`);
    await page.close();
  }
} finally {
  await browser.close();
}
console.log(results.join('\n'));
console.log(`screenshots in ${dir}`);
