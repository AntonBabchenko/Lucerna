// What dresses <html>: paint.ts from the first store on, static/theme-init.js
// before it. The script cannot import anything, so it is run here against the
// record paint.ts writes and against styles.ts for a start with no record.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  __resetPaintForTest,
  paintMode,
  paintPreview,
  paintStyle,
  readMirror,
  type StylePaint,
  writeMirror,
} from '$lib/theme/paint';
import { DEFAULT_STYLE, DEFAULT_STYLE_SINCE, defaultBuiltIn } from '$lib/theme/styles';

const script = readFileSync(resolve(process.cwd(), 'static/theme-init.js'), 'utf8');
const root = document.documentElement;
const look = () => ({
  dark: root.classList.contains('dark'),
  style: root.dataset.style,
  corners: root.dataset.corners,
  buttons: root.dataset.buttons,
  font: root.dataset.headingFont,
  accent: root.style.getPropertyValue('--accent'),
});
const FOREST: StylePaint = {
  value: 'custom:forest',
  shape: { corners: 'square', buttons: 'raised', heading_font: 'pixel' },
  tokens: { light: { '--accent': '1 2 3' }, dark: { '--accent': '4 5 6' } },
};
const CLASSIC: StylePaint = {
  value: 'classic',
  shape: { corners: 'rounded', buttons: 'flat', heading_font: 'system' },
  tokens: null,
};

beforeEach(() => {
  __resetPaintForTest();
  localStorage.clear();
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
});

describe('paint', () => {
  it('a mode change swaps the tokens of an imported style, and leaving it takes them off', () => {
    paintMode('light');
    paintStyle(FOREST);
    expect(look()).toMatchObject({ dark: false, accent: '1 2 3', corners: 'square' });
    paintMode('dark');
    expect(look()).toMatchObject({ dark: true, accent: '4 5 6' });
    paintStyle(CLASSIC);
    expect(look()).toMatchObject({ dark: true, style: 'classic', accent: '', corners: 'rounded' });
  });

  it('a preview covers the style and the mode, and leaves both as they were', () => {
    paintMode('light');
    paintStyle(CLASSIC);
    const before = look();
    paintPreview({ style: FOREST, mode: 'dark' });
    expect(look()).toMatchObject({ dark: true, accent: '4 5 6', font: 'pixel' });
    paintPreview(null);
    expect(look()).toEqual(before);
  });

  it('a mode change before the style store starts keeps the first-paint style', () => {
    writeMirror(FOREST);
    paintMode('dark');
    expect(look()).toMatchObject({ style: 'custom:forest', accent: '4 5 6' });
  });

  it('a record that is not ours is no record', () => {
    for (const raw of ['{', 'null', '7', '{"value":1}', '{"value":"x","shape":null}']) {
      localStorage.setItem('style', raw);
      expect(readMirror(), raw).toBeNull();
    }
  });
});

describe('theme-init.js', () => {
  const run = () => new Function(script)();

  it.each(['light', 'dark'] as const)('paints what paint.ts paints, in %s mode', (mode) => {
    paintMode(mode);
    paintStyle(FOREST);
    const expected = look();
    writeMirror(FOREST);
    localStorage.setItem('theme', mode);
    __resetPaintForTest();
    run();
    expect(look()).toEqual(expected);
  });

  it('paints the default style without a record or with a broken one, and keeps the mode', () => {
    const { id, shape } = defaultBuiltIn();
    paintMode('dark');
    paintStyle({ value: id, shape, tokens: null });
    const expected = look();
    localStorage.setItem('theme', 'dark');
    for (const raw of [null, '{', '7', '{"value":"x"}']) {
      __resetPaintForTest();
      if (raw === null) localStorage.removeItem('style');
      else localStorage.setItem('style', raw);
      run();
      expect(look(), String(raw)).toEqual(expected);
    }
  });
});

it('a default other than Classic names the release that announces it', () => {
  expect(DEFAULT_STYLE === 'classic').toBe(DEFAULT_STYLE_SINCE === null);
});
