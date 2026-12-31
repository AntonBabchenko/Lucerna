import { expect, type Page, test } from '@playwright/test';
import { installMockIpc, makeInstance } from './helpers/mock-ipc';

// What counts as an empty place is read from computed styles and real scrollbars,
// which only a browser resolves (rules: src/lib/window/move-by-empty-space.ts).

// Headless Chromium hides scrollbars; one of the checks needs a real one.
test.use({ launchOptions: { ignoreDefaultArgs: ['--hide-scrollbars'] } });

async function open(page: Page, ownFrame = true): Promise<void> {
  await installMockIpc(page, {
    instances: [makeInstance({ id: 'inst-1', name: 'Default' })],
    active_instance_id: 'inst-1',
  });
  await page.addInitScript((own) => {
    if (own) window.__LUCERNA_OWN_FRAME__ = true;
    const w = window as unknown as {
      __moves: number;
      __TAURI_INTERNALS__: { invoke(cmd: string, ...rest: unknown[]): Promise<unknown> };
    };
    w.__moves = 0;
    const tauri = w.__TAURI_INTERNALS__;
    const invoke = tauri.invoke.bind(tauri);
    tauri.invoke = (cmd, ...rest) => {
      if (cmd === 'plugin:window|is_maximized') return Promise.resolve(false);
      if (cmd === 'plugin:window|start_dragging') {
        w.__moves += 1;
        return Promise.resolve(null);
      }
      return invoke(cmd, ...rest);
    };
  }, ownFrame);
  await page.setViewportSize({ width: 920, height: 506 });
  await page.goto('/');
  await page.locator('[data-ui="brand"]').waitFor();
}

const moves = (page: Page) =>
  page.evaluate(() => (window as unknown as { __moves: number }).__moves);

/** Presses at the point, pulls 20 px and lets go; true when the window moved. */
async function pull(page: Page, x: number, y: number): Promise<boolean> {
  const before = await moves(page);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 3, y);
  await page.waitForTimeout(50);
  await page.mouse.move(x + 20, y + 4, { steps: 4 });
  await page.mouse.up();
  return (await moves(page)) > before;
}

/** Puts a box over the page, out of the launcher's own layout. */
async function put(page: Page, html: string): Promise<void> {
  await page.evaluate((h) => {
    const host = document.createElement('div');
    host.id = 'probe';
    host.style.cssText = 'position:fixed;left:300px;top:150px;z-index:9999';
    host.innerHTML = h;
    document.body.append(host);
  }, html);
}

test('an empty place of the page moves the window, a tab and a button do not', async ({ page }) => {
  await open(page);
  const panel = page.getByRole('tabpanel');
  const b = await panel.boundingBox();
  if (!b) throw new Error('no panel');
  expect(await pull(page, b.x + 4, b.y + b.height - 6)).toBe(true);
  const tab = await page.getByRole('tab').nth(1).boundingBox();
  if (!tab) throw new Error('no tab');
  expect(await pull(page, tab.x + 10, tab.y + tab.height / 2)).toBe(false);
});

test('a scrollbar scrolls and selectable text is selected', async ({ page }) => {
  await open(page);
  await put(
    page,
    `<div style="width:200px;height:100px;overflow-y:scroll;background:#888"><div style="height:900px"></div></div>
     <p class="selectable" style="width:200px">Some text to copy</p>
     <p id="plain" style="width:200px">A plain label</p>`,
  );
  const bar = await page
    .locator('#probe > div')
    .evaluate((e) => (e as HTMLElement).offsetWidth - e.clientWidth);
  // Without a classic scrollbar the next check would prove nothing.
  expect(bar).toBeGreaterThan(5);
  const scrolled = () => page.locator('#probe > div').evaluate((e) => e.scrollTop);
  const x = 300 + 200 - bar / 2;
  // The track, then the thumb, wherever that press has left it.
  expect(await pull(page, x, 210)).toBe(false);
  const track = await scrolled();
  expect(track).toBeGreaterThan(0);
  await page.locator('#probe > div').evaluate((e) => e.scrollTo(0, 0));
  await page.mouse.move(x, 150 + bar + 4);
  await page.mouse.down();
  await page.mouse.move(x, 150 + bar + 30, { steps: 6 });
  await page.mouse.up();
  expect(await scrolled()).toBeGreaterThan(0);
  expect(await moves(page)).toBe(0);
  expect(await pull(page, 320, 200)).toBe(true);
  const at = async (sel: string) => {
    const b = await page.locator(sel).boundingBox();
    if (!b) throw new Error(sel);
    return [b.x + 5, b.y + b.height / 2] as const;
  };
  expect(await pull(page, ...(await at('#probe .selectable')))).toBe(false);
  expect(await pull(page, ...(await at('#plain')))).toBe(true);
});

test('a dialog moves the window, the scrim around it closes it', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  const dialog = page.getByRole('dialog');
  const b = await dialog.boundingBox();
  if (!b) throw new Error('no dialog');
  expect(await pull(page, b.x + 6, b.y + 6)).toBe(true);
  await expect(dialog).toBeVisible();
  expect(await pull(page, 6, 300)).toBe(false);
  await expect(dialog).toHaveCount(0);
});

test('a press outside an open help popover closes it, even one that slips', async ({ page }) => {
  await open(page);
  // The "what is a profile" help in the left panel.
  await page.locator('aside button[aria-expanded][aria-controls]:not([role])').first().click();
  const popover = page.locator('[role="presentation"].fixed');
  await expect(popover).toHaveCount(1);
  expect(await pull(page, 600, 480)).toBe(false);
  await expect(popover).toHaveCount(0);
});

test('other systems keep to their own title bar', async ({ page }) => {
  await open(page, false);
  expect(await pull(page, 600, 480)).toBe(false);
});
