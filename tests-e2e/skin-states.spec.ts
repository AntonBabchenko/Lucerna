import { expect, test } from '@playwright/test';
import { installMockIpc, makeInstance } from './helpers/mock-ipc';

// skins.css draws edges and pictures with selectors heavier than a utility class,
// so a state said by a class alone can be painted over. Only a real browser
// resolves that: these read computed styles.

const STYLES = ['daynight', 'forged', 'bench', 'cart', 'classic'];

test.beforeEach(async ({ page }) => {
  await installMockIpc(page, {
    instances: [makeInstance({ id: 'inst-1', name: 'Default' })],
    active_instance_id: 'inst-1',
  });
  await page.goto('/');
  await page.locator('[data-ui="brand"]').waitFor();
});

for (const mode of ['light', 'dark']) {
  test(`a refused field keeps its red edge in every style, ${mode}`, async ({ page }) => {
    const painted = await page.evaluate(
      ({ styles, dark }) => {
        const root = document.documentElement;
        root.classList.toggle('dark', dark);
        const field = document.createElement('input');
        // As ServerHostingTab.svelte marks one.
        field.className = 'rounded border border-border-emphasis border-danger bg-surface';
        document.body.append(field);
        return styles.map((style) => {
          root.dataset.style = style;
          root.dataset.buttons = 'raised';
          const probe = document.createElement('i');
          probe.style.color = 'rgb(var(--danger))';
          field.after(probe);
          const danger = getComputedStyle(probe).color;
          probe.remove();
          const s = getComputedStyle(field);
          // Day and Night paints its edge as a background, the others as a border.
          const red =
            s.borderTopColor === danger && s.borderLeftColor === danger
              ? true
              : s.backgroundImage.includes(danger);
          return { style, red };
        });
      },
      { styles: STYLES, dark: mode === 'dark' },
    );
    expect(painted).toEqual(STYLES.map((style) => ({ style, red: true })));
  });
}

test('the lighthouse is drawn in blocks, the pictures inside the sidebar are not', async ({
  page,
}) => {
  const rendering = await page.evaluate(() => {
    document.documentElement.dataset.style = 'daynight';
    document.documentElement.dataset.buttons = 'raised';
    const sidebar = document.querySelector('[data-sidebar]') as HTMLElement;
    const img = document.createElement('img');
    sidebar.querySelector('[data-sidebar-content]')?.append(img);
    return {
      sidebar: getComputedStyle(sidebar).imageRendering,
      img: getComputedStyle(img).imageRendering,
    };
  });
  expect(rendering).toEqual({ sidebar: 'pixelated', img: 'auto' });
});
