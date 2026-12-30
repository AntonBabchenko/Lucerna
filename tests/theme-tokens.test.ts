// The colour table a theme file is written against: that it says what app.css
// says, that the backend knows the same names, and that every look Lucerna ships
// is readable.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import type { Theme } from '$lib/ipc/bindings';
import {
  contrastRatio,
  findings,
  misses,
  PAIRS,
  shownRatio,
  worstPerText,
} from '$lib/theme/contrast';
import { BUILT_INS, CLASSIC, CLASSIC_SHAPE } from '$lib/theme/styles';
import {
  COLOR_NAMES,
  classicPalette,
  MODES,
  type Mode,
  PAINTED_TOKENS,
  tokenOf,
  tokenValues,
} from '$lib/theme/tokens';

const read = (path: string) => readFileSync(resolve(process.cwd(), path), 'utf8');
const css = read('src/app.css').replace(/\/\*[\s\S]*?\*\//g, '');

function declarations(anchor: RegExp): Map<string, string> {
  const body = anchor.exec(css)?.[1];
  if (body === undefined) throw new Error(`${anchor} matched nothing in app.css`);
  return new Map([...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()]));
}
const CLASSIC_CSS: Record<Mode, Map<string, string>> = {
  light: declarations(/:root\s*\{([^}]*)\}/),
  dark: declarations(/\.dark\s*\{([^}]*)\}/),
};
const theme = (over: Partial<Theme>): Theme => ({
  name: 'T',
  author: null,
  light: null,
  dark: null,
  shape: { ...CLASSIC_SHAPE },
  ...over,
});

describe('the colour table', () => {
  it.each(MODES)('repeats what app.css gives Classic in %s mode', (mode) => {
    const declared = CLASSIC_CSS[mode];
    const table = classicPalette(mode);
    for (const name of COLOR_NAMES) {
      expect(declared.get(tokenOf(name)), `${name} (${tokenOf(name)})`).toBe(table[name]);
    }
  });

  it('paints only tokens that app.css declares in both modes', () => {
    for (const token of PAINTED_TOKENS) {
      for (const mode of MODES) expect(CLASSIC_CSS[mode].has(token), token).toBe(true);
    }
  });

  it('is the list the backend reads files against', () => {
    const rust = read('src-tauri/src/themes/format.rs');
    const list = /COLOR_NAMES: &\[&str\] = &\[([^\]]*)\]/.exec(rust)?.[1] ?? '';
    expect([...list.matchAll(/"(\w+)"/g)].map((m) => m[1])).toEqual(COLOR_NAMES);
  });

  it.each(['docs/THEMES.md', 'docs/THEMES.ru.md'])('is what the guide lists: %s', (path) => {
    const guide = read(path);
    for (const name of COLOR_NAMES) expect(guide, name).toContain(`| \`${name}\` |`);
  });

  it('is described the same way in both guides', () => {
    // Everything written in code: keys, values, examples. Only the prose is translated.
    const code = (path: string) =>
      (read(path).match(/```[\s\S]*?```|`[^`\n]+`/g) ?? []).map((c) =>
        c.replace(/"author": .*/, ''),
      );
    expect(code('docs/THEMES.ru.md').sort()).toEqual(code('docs/THEMES.md').sort());
  });
});

describe('the tokens of an imported theme', () => {
  it('are only what the file sets, with what follows from it', () => {
    const t = theme({ dark: { accent: '#f2cf5b', textMuted: '#aabbcc', accentText: '#ffffff' } });
    expect(tokenValues(t, 'light')).toEqual({});
    expect(tokenValues(t, 'dark')).toEqual({
      '--accent': '242 207 91',
      '--focus-ring': '242 207 91',
      '--text-muted': '170 187 204',
      '--text-placeholder': '170 187 204',
      '--accent-text': '255 255 255',
      '--prose-link': '255 255 255',
    });
  });

  it('keep a focus ring the file chose itself', () => {
    const t = theme({ dark: { accent: '#f2cf5b', focusRing: '#ffffff' } });
    expect(tokenValues(t, 'dark')['--focus-ring']).toBe('255 255 255');
  });
});

describe('contrast', () => {
  // White on Classic's solid fills (DESIGN.md, Known gaps). Not a licence for more:
  // a new entry here is a new unreadable button.
  const CLASSIC_EXEMPT: Record<Mode, string[]> = {
    light: ['onSuccess on success'],
    dark: ['onAccent on accent', 'onSuccess on success', 'onDanger on danger'],
  };

  for (const style of BUILT_INS) {
    it.each(MODES)(`${style.id} is readable in %s mode`, (mode) => {
      const exempt = style.id === CLASSIC ? CLASSIC_EXEMPT[mode] : [];
      expect(misses(style.palette(mode)).map((f) => `${f.fg} on ${f.bg}`)).toEqual(exempt);
    });

    if (style.id !== CLASSIC) {
      it(`${style.id} declares the same tokens in both of its CSS blocks`, () => {
        const light = declarations(
          new RegExp(`:root\\[data-style='${style.id}'\\]\\s*\\{([^}]*)\\}`),
        );
        const dark = declarations(
          new RegExp(`:root\\[data-style='${style.id}'\\]\\.dark\\s*\\{([^}]*)\\}`),
        );
        expect([...dark.keys()].sort()).toEqual([...light.keys()].sort());
        for (const name of COLOR_NAMES) {
          expect(light.get(tokenOf(name)), name).toBe(style.palette('light')[name]);
          expect(dark.get(tokenOf(name)), name).toBe(style.palette('dark')[name]);
        }
      });
    }
  }

  it('reports a pair only when the file has a hand in it', () => {
    // Classic's own white-on-accent misses, and this file touches neither side.
    expect(findings(theme({ dark: { page: '#101010' } }), 'dark')).toEqual([]);
    const bad = findings(theme({ dark: { textMuted: '#555555' } }), 'dark');
    expect(bad.map((f) => `${f.fg} on ${f.bg}`)).toEqual([
      'textMuted on page',
      'textMuted on surface',
      'textMuted on surfaceHover',
    ]);
    expect(findings(theme({ dark: { textMuted: '#555555' } }), 'light')).toEqual([]);
  });

  it('says one thing per text, the worst, and never rounds a miss up to its floor', () => {
    const [only, ...rest] = worstPerText(
      findings(theme({ dark: { textMuted: '#555555' } }), 'dark'),
    );
    expect(rest).toEqual([]);
    expect(only.bg).toBe('surfaceHover');
    expect(shownRatio(4.49)).toBe('4.4');
    expect(contrastRatio('255 255 255', '0 0 0')).toBeCloseTo(21);
    expect(new Set(PAIRS.map((p) => `${p.fg}/${p.bg}`)).size).toBe(PAIRS.length);
  });

  it('has nothing to say about the example in the guide', () => {
    const file = JSON.parse(read('docs/themes/example.json'));
    const example = theme({ light: file.light.colors, dark: file.dark.colors });
    for (const mode of MODES) expect(findings(example, mode)).toEqual([]);
  });
});
