import { globSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

// Dialogs open under the launcher's own window buttons (`--dialog-top`), so the
// room they have is 100vh - 68px. At the lowest window, about 500px, that is a
// little over 85vh: a taller panel has to take the smaller of the two.
const FITS_VH = 85;
const files = globSync('src/**/*.svelte')
  .map((path) => ({ path, text: readFileSync(path, 'utf8') }))
  .filter(({ text }) => text.includes('<Modal'));

describe('dialog heights', () => {
  it('stay in the room under the window buttons', () => {
    const tooTall = files.flatMap(({ path, text }) =>
      [...text.matchAll(/(?<![\w-])(?:max-)?h-\[([^\]]*?(\d+)vh[^\]]*)\]/g)]
        .filter(([, value, vh]) => Number(vh) > FITS_VH && !value.includes('--dialog-max-h'))
        .map(([cls]) => `${path}: ${cls}`),
    );
    expect(tooTall).toEqual([]);
  });

  it('are found at all', () => {
    expect(files.length).toBeGreaterThan(30);
  });
});
