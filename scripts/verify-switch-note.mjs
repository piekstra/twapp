// Checks the note a move by the card to another session leaves over the
// terminal: who it moved to, a way back, and that it clears the status pill.
// Run with the dev server up: node scripts/verify-switch-note.mjs
import assert from 'node:assert/strict';
import path from 'node:path';

process.env.TWAPP_ASK_CARD_LIB = '1';
const { open, browser, dir } = await import('./verify-ask-card.mjs');

const box = (page, selector) => page.locator(selector).first().boundingBox();
const apart = (a, b) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;
const shown = (page) => page.locator('.panel-title').first().innerText().then((t) => t.trim());

async function check(theme, options = {}, label = 'wide') {
  const page = await open(theme, options);
  const card = page.locator('.ask-card');
  await card.waitFor();
  await page.waitForTimeout(1100);
  const before = await shown(page);
  const link = card.locator('.ask-card-from .link-button');
  const target = (await link.innerText()).trim();
  assert.notEqual(target, before, 'the card names another session');
  await link.click();

  const note = page.locator('.switch-note');
  await note.waitFor();
  await page.screenshot({ path: path.join(dir, `switch-flash-${label}-${theme}.png`) });
  assert.match(await note.innerText(), new RegExp(`Now in\\s+${target}`));
  assert.equal(await shown(page), target, 'the window moved');
  assert.equal(await page.locator('.switch-edge').count(), 1, 'the terminal edge is tinted');
  const back = note.getByRole('button', { name: /^Back to / });
  assert.equal(await back.count(), 1, 'a way back');
  const place = await box(page, '.switch-note');
  const host = await box(page, '.hub-terminal-stack');
  assert.ok(place.x >= host.x && place.x + place.width <= host.x + host.width, `inside the terminal (${label})`);
  for (const other of ['.run-pill', '.ask-card', '.ask-count']) {
    if (await page.locator(other).count()) assert.ok(apart(place, await box(page, other)), `clear of ${other} (${label})`);
  }
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(dir, `switch-${label}-${theme}.png`) });

  // Hovering holds it past its time; leaving lets it go.
  await note.hover();
  await page.waitForTimeout(6500);
  assert.equal(await note.count(), 1, 'held while the pointer is on it');

  await back.click();
  await note.waitFor({ state: 'detached' });
  assert.equal(await shown(page), before, 'Back returns to where the user was');

  // A move the user makes in the list clears the note at once.
  await link.click();
  await note.waitFor();
  assert.equal(await page.locator('.hub-terminal-stack .sr-only[role="status"]', { hasText: `Now in ${target}` }).count(), 1, 'said on a status line that was already there');
  await page.locator('.rail-row:not(.selected)').filter({ hasNotText: target }).first().click();
  await note.waitFor({ state: 'detached' });

  // As does the overview: coming back does not show it, or flash, again.
  await link.click();
  await note.waitFor();
  await page.keyboard.press('Meta+0');
  await page.locator('.hub-terminal-area').waitFor({ state: 'hidden' });
  await page.keyboard.press('Meta+0');
  await page.locator('.hub-terminal-area').waitFor();
  assert.equal(await note.count(), 0, 'gone after the overview');
  assert.equal(await page.locator('.switch-edge').count(), 0, 'no second flash');

  // The keyboard in the note holds it; Dismiss sends the keyboard back to the terminal.
  await page.locator('.rail-row').filter({ hasText: before }).first().click();
  await page.waitForTimeout(1100);
  await link.click();
  await note.waitFor();
  await note.getByRole('button', { name: /^Dismiss/ }).focus();
  await page.waitForTimeout(6500);
  assert.equal(await note.count(), 1, 'held while the keyboard is in it');
  await page.keyboard.press('Enter');
  await note.waitFor({ state: 'detached' });
  assert.equal(await page.evaluate(() => document.activeElement?.classList.contains('xterm-helper-textarea')), true, 'the keyboard is back in the terminal');

  // An answer the card sends into its session moves there too, and the card
  // stays where it was under the pointer.
  await page.evaluate(() => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      const out = await invoke(cmd, args);
      return cmd === 'hub_ask_close' ? true : out;
    };
  });
  await page.locator('.rail-row').filter({ hasText: before }).first().click();
  await page.waitForTimeout(1100);
  for (let i = 0; i < 4 && !(await card.innerText()).includes('Which numerals'); i++) await card.getByRole('button', { name: 'Next' }).click();
  const decider = (await link.innerText()).trim();
  const cardTop = (await box(page, '.ask-card')).y;
  await page.waitForTimeout(1100);
  await card.getByRole('button', { name: 'Tall numerals', exact: true }).click();
  await note.waitFor();
  assert.match(await note.innerText(), new RegExp(`Now in\\s+${decider}`), 'an answer sent into its session moves there');
  assert.equal(await shown(page), decider);
  if (await card.count()) assert.equal((await box(page, '.ask-card')).y, cardTop, 'the card does not move');
  await page.screenshot({ path: path.join(dir, `switch-answer-${label}-${theme}.png`) });
  await page.close();
}

// With reduced motion, no flash and no slide; the note still says the move.
async function reduced(theme) {
  const page = await open(theme);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  const card = page.locator('.ask-card');
  await card.waitFor();
  await page.waitForTimeout(1100);
  await card.locator('.ask-card-from .link-button').click();
  const note = page.locator('.switch-note');
  await note.waitFor();
  assert.equal(await page.locator('.switch-edge').evaluate((e) => getComputedStyle(e).display), 'none', 'no flash');
  assert.equal(await note.evaluate((e) => getComputedStyle(e).animationName), 'none', 'no slide');
  await page.close();
}

try {
  await Promise.all(['light', 'dark'].map(reduced));
  await Promise.all(['light', 'dark'].flatMap((theme) => [
    check(theme),
    check(theme, { width: 900, height: 600, layout: { sidebarWidth: 480 } }, 'narrow'),
  ]));
  console.log(JSON.stringify({ artifacts: dir, checked: 4 }));
} finally {
  await browser.close();
}
