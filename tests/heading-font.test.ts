// The pixel heading font has to hold every letter of the two languages Lucerna is
// written in. A letter it lacks falls back to another font inside the same word,
// and nothing else reports it: Pixelify Sans shipped without the Cyrillic О and П.
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { brotliDecompressSync } from 'node:zlib';
import { describe, expect, it } from 'vitest';

const ROOT = process.cwd();
const CMAP = 0; // Index in WOFF2's table of known tags.
const GLYF = 10;
const LOCA = 11;

/** The cmap table of a WOFF2 file (https://www.w3.org/TR/WOFF2/#table_dir_format). */
function cmapOf(file: string): Buffer {
  const b = readFileSync(file);
  expect(b.toString('latin1', 0, 4)).toBe('wOF2');
  let at = 48;
  const base128 = () => {
    let n = 0;
    for (;;) {
      const byte = b.readUInt8(at++);
      n = n * 128 + (byte & 0x7f);
      if (byte < 0x80) return n;
    }
  };
  let offset = 0;
  let found: { start: number; length: number } | null = null;
  for (let i = b.readUInt16BE(12); i > 0; i--) {
    const flags = b.readUInt8(at++);
    const tag = flags & 0x3f;
    if (tag === 0x3f) at += 4;
    const original = base128();
    const untransformed = tag === GLYF || tag === LOCA ? 3 : 0;
    const length = flags >> 6 === untransformed ? original : base128();
    if (tag === CMAP) found = { start: offset, length };
    offset += length;
  }
  if (found === null) throw new Error(`${file} has no cmap`);
  const data = brotliDecompressSync(b.subarray(at, at + b.readUInt32BE(20)));
  return data.subarray(found.start, found.start + found.length);
}

/** Code points a font maps to a real glyph, from its format 4 subtables. */
function codePoints(file: string): Set<number> {
  const t = cmapOf(file);
  const out = new Set<number>();
  for (let i = 0; i < t.readUInt16BE(2); i++) {
    const s = t.readUInt32BE(4 + i * 8 + 4);
    if (t.readUInt16BE(s) !== 4) continue;
    const size = t.readUInt16BE(s + 6); // segCountX2
    for (let seg = 0; seg < size; seg += 2) {
      const end = t.readUInt16BE(s + 14 + seg);
      const start = t.readUInt16BE(s + 16 + size + seg);
      const delta = t.readUInt16BE(s + 16 + size * 2 + seg);
      const rangeAt = s + 16 + size * 3 + seg;
      const range = t.readUInt16BE(rangeAt);
      for (let c = start; c <= end && c < 0xffff; c++) {
        const glyph = range === 0 ? c : t.readUInt16BE(rangeAt + range + (c - start) * 2);
        if ((range === 0 || glyph !== 0) && ((glyph + delta) & 0xffff) !== 0) out.add(c);
      }
    }
  }
  return out;
}

/** The faces of the stylesheet the layout imports: what the browser may pick from. */
function faces() {
  const layout = readFileSync(join(ROOT, 'src/routes/+layout.svelte'), 'utf8');
  const css = /import '(@fontsource\/[^']+\.css)'/.exec(layout)?.[1];
  if (css === undefined) throw new Error('the layout imports no heading font');
  const path = join(ROOT, 'node_modules', css);
  return [...readFileSync(path, 'utf8').matchAll(/@font-face\s*{([^}]*)}/g)].map(([, body]) => {
    const file = /url\(([^)]+\.woff2)\)/.exec(body)?.[1] ?? '';
    const ranges = (/unicode-range:([^;]+);/.exec(body)?.[1] ?? 'U+0-10FFFF').split(',').map((r) =>
      r
        .trim()
        .slice(2)
        .split('-')
        .map((h) => Number.parseInt(h, 16)),
    );
    const has = codePoints(join(dirname(path), file));
    return {
      family: /font-family:\s*'([^']+)'/.exec(body)?.[1],
      shows: (c: number) => has.has(c) && ranges.some(([from, to = from]) => c >= from && c <= to),
    };
  });
}

describe('the pixel heading font', () => {
  const all = faces();
  const missing = (letters: string) =>
    [...letters, ...letters.toUpperCase()].filter(
      (l) => !all.some((f) => f.shows(l.codePointAt(0) ?? 0)),
    );

  it.each([
    ['Russian', 'абвгдеёжзийклмнопрстуфхцчшщъыьэюя'],
    ['English', 'abcdefghijklmnopqrstuvwxyz'],
    ['digits and punctuation', '0123456789.,:;!?()-–—«»"\''],
  ])('has every letter: %s', (_name, letters) => {
    expect(missing(letters)).toEqual([]);
  });

  it('tells a letter it does not have', () => {
    expect(missing('漢')).toContain('漢');
  });

  it('is the font the styles name', () => {
    const family = `'${all[0]?.family}'`;
    expect(readFileSync(join(ROOT, 'src/app.css'), 'utf8')).toContain(`--font-heading: ${family}`);
    expect(readFileSync(join(ROOT, 'src/lib/theme/ThemeSwatch.svelte'), 'utf8')).toContain(family);
  });
});
