// skins.css finds elements by data-* hooks. A hook renamed on one side only
// undresses an element in every style of Lucerna's own, and nothing else fails.
import { readdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

const src = resolve(process.cwd(), 'src');
const css = readFileSync(resolve(src, 'lib/theme/skins.css'), 'utf8').replace(
  /\/\*[\s\S]*?\*\//g,
  '',
);
const markup = readdirSync(src, { recursive: true, encoding: 'utf8' })
  .filter((file) => file.endsWith('.svelte'))
  .map((file) => readFileSync(resolve(src, file), 'utf8'))
  .join('\n');

const unique = (matches: Iterable<RegExpMatchArray>) =>
  [...new Set([...matches].map((m) => m[1]))].sort();

describe('the hooks skins.css draws by', () => {
  const styled = unique(css.matchAll(/\[data-ui='([^']+)'\]/g));
  // `data-ui="x"` and the quoted names `data-ui={…}` can give (not the ones it compares with).
  const attributes = [...markup.matchAll(/data-ui=(?:"([^"]+)"|\{([^}]+)\})/g)];
  const carried = new Set(
    attributes.flatMap(([, plain, expr]) =>
      plain
        ? [plain]
        : [...(expr ?? '').replace(/=== '[^']+'/g, '').matchAll(/'([^']+)'/g)].map((m) => m[1]),
    ),
  );

  it('are all on some element', () => {
    expect(styled.length).toBeGreaterThan(10);
    expect(styled.filter((name) => !carried.has(name))).toEqual([]);
  });

  it('are all drawn by some style', () => {
    expect([...carried].filter((name) => !styled.includes(name))).toEqual([]);
  });

  it('include every other data attribute it names', () => {
    const names = unique(css.matchAll(/\[(data-(?!ui\b|style\b|buttons\b)[a-z-]+)/g));
    expect(names).toContain('data-sidebar');
    expect(names.filter((name) => !new RegExp(`\\s${name}[\\s=>]`).test(markup))).toEqual([]);
  });
});
