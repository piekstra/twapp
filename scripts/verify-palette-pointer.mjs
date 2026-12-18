// Headless check that the command palette's top match keeps Enter while the
// pointer rests over the list: typing redraws the list under a still pointer,
// which must not pick the item under it. Moving the pointer still does.
import fs from 'node:fs/promises';
import assert from 'node:assert/strict';
const playwright = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { chromium } = playwright.default || playwright;
const snapshot = JSON.parse(await fs.readFile(new URL('./fixtures/parked-lane.json', import.meta.url), 'utf8'));

const browser = await chromium.launch({ headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.addInitScript(({ snapshot }) => {
    let counter = 0;
    window.__THEME = 'light';
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback: () => ++counter,
      unregisterCallback: () => {},
      invoke: async (cmd) => {
        if (cmd === 'hub_snapshot') return structuredClone(snapshot);
        if (cmd === 'list_all_sessions') return { sessions: [] };
        if (cmd === 'get_theme_preference') return 'light';
        if (cmd === 'get_global_config') return { agent_providers: ['claude'] };
        if (cmd === 'get_notes' || cmd === 'get_session_history') return [];
        if (cmd === 'get_font_family_preference') return 'monospace';
        if (cmd === 'plugin:app|version') return '0.0.0';
        if (cmd === 'plugin:event|listen') return ++counter;
        return null;
      },
    };
  }, { snapshot });
  await page.goto(process.env.TWAPP_URL || 'http://localhost:1420');
  await page.locator('.hub').first().waitFor();
  await page.keyboard.press('Meta+k');
  const input = page.locator('.palette-input');
  await input.waitFor();
  const items = page.locator('.palette-item');
  await items.nth(3).waitFor();
  // The pointer comes to rest over the fourth item, then the user types.
  const box = await items.nth(3).boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await input.focus();
  for (const q of ['', 'c', 'co', 'con', 'conv']) {
    await input.fill(q);
    await page.waitForTimeout(150);
    const active = await items.evaluateAll((els) => els.findIndex((el) => el.classList.contains('active')));
    assert.equal(active, 0, `after typing "${q}" the top match is chosen, not the item under the pointer`);
  }
  // A pointer that moves still chooses.
  const count = await items.count();
  const target = Math.min(1, count - 1);
  const second = await items.nth(target).boundingBox();
  await page.mouse.move(second.x + 20, second.y + second.height / 2, { steps: 4 });
  const active = await items.evaluateAll((els) => els.findIndex((el) => el.classList.contains('active')));
  assert.equal(active, target, 'moving the pointer chooses the item under it');
  console.log(JSON.stringify({ ok: true, items: count }));
} finally {
  await browser.close();
}
