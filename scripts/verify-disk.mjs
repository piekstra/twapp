// Headless checks of the free-disk reading in the panel footer and the
// low-disk note, in both themes and at three sidebar widths; native commands
// use synthetic session data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const base = JSON.parse(await fs.readFile(new URL('./fixtures/hide-stopped.json', import.meta.url), 'utf8'));
const dir = process.env.TWAPP_ARTIFACT_DIR || await fs.mkdtemp(path.join(os.tmpdir(), 'twapp-disk-ui-'));
await fs.mkdir(dir, { recursive: true });
const GB = 1e9;
const disk = (free, level) => ({
  free_bytes: free * GB, total_bytes: 995 * GB, warn_below_bytes: 80 * GB, min_free_bytes: 40 * GB, level,
  guard: { at: Math.floor(Date.now() / 1000) - 600, freed_kib: 3906250, removed: 12 },
});
const browser = await chromium.launch({ headless: true });
const results = [];
try {
  for (const [theme, side] of [['light', 'right'], ['dark', 'right'], ['light', 'left'], ['dark', 'left']]) {
    for (const width of [260, 340, 480]) {
      for (const [free, level] of [[200, 'ok'], [66, 'low'], [31, 'critical']]) {
        const snapshot = { ...base, selected: base.sessions[0].key, disk: disk(free, level) };
        const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: theme });
        const page = await context.newPage();
        await page.route('https://api.github.com/**', r => r.abort());
        await page.addInitScript(({ theme, snapshot, width, side }) => {
          localStorage.setItem('twapp-layout', JSON.stringify({ mode: side, sidebarWidth: width, switcherCollapsedLanes: [] }));
          window.__THEME = theme;
          let counter = 0;
          window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
          window.__TAURI_INTERNALS__ = {
            metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
            transformCallback: () => ++counter,
            unregisterCallback: () => {},
            invoke: async (cmd) => {
              if (cmd === 'hub_snapshot') return snapshot;
              if (cmd === 'start_disk_cleanup') { window.__cleanups = (window.__cleanups ?? 0) + 1; return snapshot.sessions[0]?.key ?? null; }
              if (cmd === 'hub_session_disk') return { running: false, sessions: [] };
              if (cmd === 'hub_outside_agents') return [];
              if (cmd === 'get_theme_preference') return theme;
              if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
              if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
              if (cmd === 'get_ticket') return null;
              if (cmd === 'get_font_family_preference') return 'monospace';
              if (cmd === 'plugin:app|version') return '0.6.999';
              if (cmd === 'plugin:event|listen') return ++counter;
              return null;
            },
          };
        }, { theme, snapshot, width, side });
        await page.goto(process.env.TWAPP_URL || 'http://127.0.0.1:1420');
        const reading = page.locator('.disk-free');
        await reading.waitFor();
        assert.equal(await reading.evaluate((el) => el.firstChild.textContent), level === 'ok' ? `${free} GB free` : `${free} GB free · ${level}`);
        // The details show on keyboard focus, inside the window, and are its description.
        const details = page.locator('#disk-free-details');
        assert.equal(await details.isVisible(), false);
        // Focus after a key press: :focus-visible applies as for a keyboard user.
        await page.keyboard.press('Shift');
        await reading.focus();
        assert.ok(await reading.evaluate((el) => el.matches(':focus-visible')));
        assert.ok(await details.isVisible(), 'details show on keyboard focus');
        assert.ok((await details.innerText()).includes('none is woken after a restart below 40 GB'));
        const db = await details.boundingBox();
        const fb = await page.locator('.panel-footer').boundingBox();
        assert.ok(db.x >= fb.x && db.x + db.width <= fb.x + fb.width + 0.5 && db.y >= 0, `details outside the sidebar at ${side} ${width}`);
        // The pointer can move from the reading onto them without closing them.
        const rb = await reading.boundingBox();
        await page.mouse.move(rb.x + rb.width / 2, rb.y + rb.height / 2);
        await page.mouse.move(rb.x + rb.width / 2, db.y + db.height - 2, { steps: 8 });
        assert.ok(await details.isVisible(), 'details close on the way to them');
        // Escape closes them, and focus or pointer entry brings them back.
        await reading.focus();
        await page.keyboard.press('Escape');
        assert.equal(await details.isVisible(), false, 'Escape closes the details');
        await page.mouse.move(0, 0);
        await reading.hover();
        assert.ok(await details.isVisible());
        if (width === 260) await page.screenshot({ path: path.join(dir, `disk-details-${level}-${theme}-${side}.png`) });
        await reading.evaluate((el) => el.blur());
        assert.equal(await page.locator('.disk-announcer').innerText(), { ok: '', low: 'Disk low', critical: 'Disk critically low' }[level]);
        assert.ok((await reading.getAttribute('class')).includes(`level-${level}`));
        assert.ok((await page.locator('#disk-free-details').textContent()).includes('removed 12 items, 4 GB'));
        // Footer items stay inside the sidebar.
        const footer = await page.locator('.panel-footer').boundingBox();
        for (const el of await page.locator('.panel-footer > *').all()) {
          const b = await el.boundingBox();
          assert.ok(b.x >= footer.x - 0.5 && b.x + b.width <= footer.x + footer.width + 0.5, `footer item overflows at ${width}`);
        }
        const note = page.locator('.window-banners .restart-note', { hasText: 'Disk' });
        if (level === 'ok') {
          assert.equal(await note.count(), 0);
        } else {
          const text = await note.innerText();
          assert.ok(text.includes(level === 'low' ? 'Disk low: 66 GB free, under 80 GB' : 'Disk critically low: 31 GB free'), text);
          assert.ok(text.includes('The disk guard last ran 10 min ago'), text);
        }
        if (width === 340 && side === 'right') {
          await page.screenshot({ path: path.join(dir, `disk-${level}-${theme}.png`) });
        }
        if (level !== 'ok') {
          await note.getByRole('button', { name: 'Free up space' }).click();
          await page.waitForFunction(() => window.__cleanups === 1);
          await note.getByRole('button', { name: 'Free up space' }).waitFor();
          await note.getByRole('button', { name: 'Dismiss' }).focus();
          await page.keyboard.press('Enter');
          assert.equal(await note.count(), 0);
          await page.waitForTimeout(50);
          assert.notEqual(await page.evaluate(() => document.activeElement.tagName), 'BODY', 'focus fell to the page');
          // Light-theme contrast of the low reading: at least 4.5:1 on its surface.
          if (level === 'low' && theme === 'light') {
            const ratio = await reading.evaluate((el) => {
              const rgb = (c) => c.match(/\d+/g).slice(0, 3).map(Number);
              const lum = ([r, g, b]) => [r, g, b].map((v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }).reduce((a, v, i) => a + v * [0.2126, 0.7152, 0.0722][i], 0);
              let bg = el; let color = 'rgba(0, 0, 0, 0)';
              while (bg && (color = getComputedStyle(bg).backgroundColor).endsWith(', 0)')) bg = bg.parentElement;
              const [a, b] = [lum(rgb(getComputedStyle(el).color)), lum(rgb(color))].sort((x, y) => y - x);
              return (a + 0.05) / (b + 0.05);
            });
            assert.ok(ratio >= 4.5, `low reading contrast ${ratio.toFixed(2)}`);
          }
        }
        results.push({ theme, side, width, level });
        await context.close();
      }
    }
  }
} finally {
  await browser.close();
}
console.log(JSON.stringify({ dir, checked: results.length }, null, 2));
