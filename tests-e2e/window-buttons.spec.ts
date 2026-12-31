import { expect, type Locator, type Page, test } from '@playwright/test';
import { installMockIpc, makeInstance } from './helpers/mock-ipc';

// The launcher's own window buttons share the tab row. What is asserted here is
// geometry and hit-testing, which only a real browser resolves: nothing may lie
// under the buttons, and nothing that opens may cover them.

// skins.css gives these rows sizes of its own.
const STYLES = ['daynight', 'forged', 'bench', 'cart', 'classic'];
// The own frame is Windows only, but CI runs on Linux, whose fonts are up to 13 %
// wider. So the text counts as wide as it is in Segoe UI (px at a 16px font), and
// only what is around it is measured. Changed a label? Take the new width from a run
// on Windows, which checks these.
const LABELS = {
  en: { text: 'Overview Add-ons Worlds Screenshots Settings', segoe: 319.7 },
  ru: { text: 'Обзор Дополнения Миры Скриншоты Настройки', segoe: 348.9 },
  'zh-Hans': { text: '概述 附加组件 世界 截图 设置', segoe: 192 },
};
const LOWEST = { width: 920, height: 506 };

async function open(page: Page, ownFrame = true, language = 'en'): Promise<void> {
  await installMockIpc(page, {
    instances: [makeInstance({ id: 'inst-1', name: 'Default' })],
    active_instance_id: 'inst-1',
  });
  // After the mock, which keeps what is patched into its settings.
  await page.addInitScript((lang) => {
    const { __TAURI_INTERNALS__: tauri } = window as unknown as {
      __TAURI_INTERNALS__: { invoke(cmd: string, args: unknown): Promise<unknown> };
    };
    void tauri.invoke('app_settings_patch_general', { patch: { language: lang } });
  }, language);
  if (ownFrame) {
    // What the backend's init script does on Windows (window/frame.rs).
    await page.addInitScript(() => {
      window.__LUCERNA_OWN_FRAME__ = true;
    });
  }
  await page.setViewportSize(LOWEST);
  await page.goto('/');
  await page.locator('[data-ui="brand"]').waitFor();
}

const buttons = (page: Page) => page.getByTestId('window-buttons');

async function box(locator: Locator) {
  const b = await locator.boundingBox();
  if (!b) throw new Error('not on screen');
  return { ...b, right: b.x + b.width, bottom: b.y + b.height };
}

async function wear(page: Page, style: string): Promise<void> {
  await page.evaluate((s) => {
    const root = document.documentElement;
    root.dataset.style = s;
    root.dataset.headingFont = s === 'classic' ? 'system' : 'pixel';
    root.dataset.buttons = s === 'classic' || s === 'cart' ? 'flat' : 'raised';
  }, style);
}

/** The topmost element at the middle of the close button belongs to it. */
async function closeIsOnTop(page: Page): Promise<boolean> {
  return page.evaluate(() => {
    const close = document.querySelector('.window-buttons .close');
    const r = close?.getBoundingClientRect();
    if (!close || !r) return false;
    return close.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
  });
}

/** The tab row's labels: what they say, how wide they are here, their font size. */
async function labels(page: Page) {
  return page.locator('[data-window-row] > [role=tab]').evaluateAll((tabs) => {
    const range = document.createRange();
    const width = (tab: Element) => {
      range.selectNodeContents(tab);
      return range.getBoundingClientRect().width;
    };
    return {
      text: tabs.map((tab) => tab.textContent?.trim()).join(' '),
      width: tabs.reduce((sum, tab) => sum + width(tab), 0),
      font: Number.parseFloat(getComputedStyle(tabs[0]).fontSize),
    };
  });
}

for (const [locale, label] of Object.entries(LABELS)) {
  for (const width of [LOWEST.width, 820]) {
    test(`the tabs end before the window buttons: ${locale}, ${width}px`, async ({ page }) => {
      await open(page, true, locale);
      // Without this a language that was not applied would pass as English.
      await expect(page.locator('html')).toHaveAttribute('lang', locale);
      await page.setViewportSize({ width, height: LOWEST.height });
      // A row that is too narrow breaks "Add-ons" at the hyphen instead of growing.
      await page.addStyleTag({ content: '[data-window-row] > [role=tab] { white-space: nowrap }' });
      for (const style of STYLES) {
        await wear(page, style);
        const here = await labels(page);
        const segoe = (label.segoe * here.font) / 16;
        expect(here.text).toBe(label.text);
        if (process.platform === 'win32') expect(Math.abs(here.width - segoe)).toBeLessThan(2);
        const last = await box(page.locator('[data-window-row] > [role=tab]').last());
        const right = last.right - here.width + segoe;
        expect(right, style).toBeLessThanOrEqual((await box(buttons(page))).x);
      }
    });
  }
}

test('a dialog opens under the window buttons and fits the lowest window', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Browse modpacks' }).click();
  const dialog = await box(page.getByRole('dialog'));
  expect(dialog.y).toBeGreaterThanOrEqual((await box(buttons(page))).bottom);
  expect(dialog.bottom).toBeLessThanOrEqual(LOWEST.height);
  expect(await closeIsOnTop(page)).toBe(true);
});

test('mini mode keeps them inside the Lucerna row, clear of its button', async ({ page }) => {
  await open(page);
  await page.locator('[data-ui="brand"] button').click();
  await page.setViewportSize({ width: 240, height: 620 });
  for (const style of STYLES) {
    await wear(page, style);
    const row = await box(page.locator('[data-ui="brand"]'));
    const own = await box(buttons(page));
    const name = await box(page.locator('[data-ui="brand"] .font-heading'));
    const expand = await box(page.locator('[data-ui="brand"] button'));
    expect(name.right, style).toBeLessThanOrEqual(expand.x);
    expect(expand.right, style).toBeLessThanOrEqual(own.x);
    expect(own.right, style).toBeLessThanOrEqual(row.right);
    expect(own.y, style).toBeGreaterThanOrEqual(row.y);
    expect(own.bottom, style).toBeLessThanOrEqual(row.bottom);
  }
});

test('the first-run tour leaves the window buttons and the drag areas usable', async ({ page }) => {
  await open(page);
  await page.evaluate(() => document.body.setAttribute('data-tour-active', 'true'));
  expect(await closeIsOnTop(page)).toBe(true);
  const events = (selector: string) =>
    page
      .locator(selector)
      .first()
      .evaluate((el) => getComputedStyle(el).pointerEvents);
  expect(await events('[data-window-row]')).toBe('auto');
  expect(await events('[data-window-row] > [role=tab]')).toBe('none');
  expect(await events('[data-ui="brand"] button')).toBe('none');
});

test('without the own frame nothing is drawn or reserved', async ({ page }) => {
  await open(page, false);
  await expect(buttons(page)).toHaveCount(0);
  await expect(page.locator('[data-tauri-drag-region]')).toHaveCount(0);
  const row = page.locator('[data-window-row]');
  expect(await row.evaluate((el) => getComputedStyle(el).paddingRight)).toBe('12px');
});
