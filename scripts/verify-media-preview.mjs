// Headless WebKit check of a video attached to a decision: a click on it, on
// the card over the session, plays it in the window with sound, at the size
// --attach allows. A sound file plays too, and a file the window cannot play
// says so and still offers the Mac's player. Needs ffmpeg, which makes the
// files. Native commands use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { webkit } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-media-preview-'));
await fs.mkdir(dir, { recursive: true });

const made = await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-media-made-'));
const ffmpeg = (...args) => execFileSync('ffmpeg', ['-v', 'error', '-y', ...args]);
const sound = ['-f', 'lavfi', '-i', 'sine=frequency=330:duration=8'];
ffmpeg('-f', 'lavfi', '-i', 'testsrc2=size=1280x720:rate=30:duration=8', ...sound, '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p',
  '-b:v', '18M', '-minrate', '18M', '-maxrate', '18M', '-bufsize', '18M', '-x264-params', 'nal-hrd=cbr', '-c:a', 'aac', path.join(made, 'walkthrough.mp4'));
ffmpeg(...sound, '-c:a', 'aac', path.join(made, 'theme.m4a'));
await fs.writeFile(path.join(made, 'broken.mov'), 'not a movie');
const size = (await fs.stat(path.join(made, 'walkthrough.mp4'))).size;
assert.ok(size > 15e6 && size < 20 * 1024 * 1024, `about the size --attach allows (${size})`);

const names = ['walkthrough.mp4', 'theme.m4a', 'broken.mov'];
const snapshot = { ...structuredClone(base), selected: base.sessions[0].key };
for (const s of snapshot.sessions) s.status.state = 'your_turn';
snapshot.sessions[1].asks = [{
  id: 'v1', kind: 'decision', title: 'Does the music fit the walkthrough?', status: 'open', created_at: new Date().toISOString(),
  options: ['Yes', 'Another track'], attachments: names.map((n) => `/work/media/${n}`),
}];

const browser = await webkit.launch({ headless: true });
try {
  for (const theme of ['light', 'dark']) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 820 }, colorScheme: theme });
    page.setDefaultTimeout(10_000);
    await page.route('https://api.github.com/**', (r) => r.abort());
    await page.route('**/made/*', async (r) => r.fulfill({ body: await fs.readFile(path.join(made, path.basename(r.request().url()))) }));
    await page.addInitScript(({ theme, snapshot }) => {
      window.__THEME = theme;
      window.__opened = [];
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
          if (cmd === 'read_media') return (await fetch(`/made/${args.path.split('/').pop()}`)).arrayBuffer();
          if (cmd === 'open_media') window.__opened.push(args.path);
          return null;
        },
      };
    }, { theme, snapshot });
    await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420', { timeout: 30_000 });
    const tiles = page.locator('.ask-card .ask-files .image-tile');
    await tiles.nth(2).waitFor();
    await page.locator('.ask-card-body:not(.arming)').waitFor();

    await tiles.nth(0).click();
    await page.locator('video').waitFor();
    // A browser may refuse to start a sound by itself; twapp's window does not.
    const played = await page.evaluate(async () => {
      const video = document.querySelector('video');
      await video.play().catch(() => { video.muted = true; return video.play(); });
      await new Promise((done) => { const id = setInterval(() => { if (video.currentTime > 0.5) { clearInterval(id); done(); } }, 50); });
      return { width: video.videoWidth, seconds: Math.round(video.duration), sound: video.webkitAudioDecodedByteCount > 0 || video.audioTracks?.length > 0 };
    });
    assert.deepEqual(played, { width: 1280, seconds: 8, sound: true });
    const panel = await page.locator('.file-preview-panel').boundingBox();
    const video = await page.locator('video').boundingBox();
    assert.ok(video.x >= panel.x && video.y + video.height <= panel.y + panel.height, 'the video fits the panel');
    await page.screenshot({ path: path.join(dir, `video-${theme}.png`) });
    await page.getByRole('button', { name: 'Open in player' }).click();
    assert.deepEqual(await page.evaluate(() => [window.__opened, document.querySelector('video').paused]), [['/work/media/walkthrough.mp4'], true]);
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('video'));

    await tiles.nth(1).click();
    await page.waitForFunction(() => document.querySelector('audio')?.duration > 7);
    await page.keyboard.press('Escape');

    await tiles.nth(2).click();
    await page.getByText('This window cannot play the file').waitFor();
    assert.equal(await page.getByRole('button', { name: 'Open in player' }).count(), 1);
    await page.close();
  }
  console.log(JSON.stringify({ artifacts: dir, checked: 2, megabytes: Math.round(size / 1e5) / 10 }));
} finally {
  await browser.close();
  await fs.rm(made, { recursive: true, force: true });
}
