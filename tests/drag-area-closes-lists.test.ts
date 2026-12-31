import { render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import '$lib/i18n';
import Select from '$lib/ui/Select.svelte';

// Tauri's drag.js is an init script: its document listener comes before any of the
// page's, and on a drag area it stops the press for the listeners after it. A list
// has to close all the same.
const drag = (e: MouseEvent) => {
  if ((e.target as Element).hasAttribute('data-tauri-drag-region')) e.stopImmediatePropagation();
};
let area: HTMLElement;

beforeEach(() => {
  document.addEventListener('mousedown', drag);
  area = document.createElement('div');
  area.setAttribute('data-tauri-drag-region', '');
  document.body.append(area);
});
afterEach(() => {
  document.removeEventListener('mousedown', drag);
  area.remove();
});

it('an open list closes when a drag area is pressed', async () => {
  render(Select, {
    props: {
      value: 'a',
      options: [
        { value: 'a', label: 'A' },
        { value: 'b', label: 'B' },
      ],
      ariaLabel: 'Letters',
      onChange: vi.fn(),
    },
  });
  screen.getByRole('combobox').click();
  await tick();
  expect(screen.queryByRole('listbox')).not.toBeNull();
  area.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
  await tick();
  expect(screen.queryByRole('listbox')).toBeNull();
});
