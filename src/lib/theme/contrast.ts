// Which colours must stay readable on which (WCAG 2.1), and by how much. One
// table for the import dialog and for the tests that hold the built-in styles.
import type { Theme } from '$lib/ipc/bindings';
import { type ColorName, type Mode, ownColors, type Palette, palette } from './tokens';

/** Normal-size text. */
const TEXT = 4.5;
/** An edge or a mark a control stands on. */
const MARK = 3;

/** What is read: text, a label, an edge, a mark. */
export type TextName = Extract<
  ColorName,
  | 'text'
  | 'textSecondary'
  | 'textMuted'
  | 'accentText'
  | 'successText'
  | 'warningText'
  | 'dangerText'
  | 'onAccent'
  | 'onSuccess'
  | 'onDanger'
  | 'borderStrong'
  | 'relation'
>;
/** What it is read on. */
export type FillName = Extract<
  ColorName,
  | 'page'
  | 'surface'
  | 'surfaceHover'
  | 'accentSoft'
  | 'successSoft'
  | 'warningSoft'
  | 'dangerSoft'
  | 'accent'
  | 'success'
  | 'danger'
  | 'controlThumb'
>;
export type Pair = { fg: TextName; bg: FillName; min: number };

const TEXT_TIERS: readonly TextName[] = [
  'text',
  'textSecondary',
  'textMuted',
  'accentText',
  'successText',
  'warningText',
  'dangerText',
];
/** Every neutral fill a row can wear; a hovered row paints the third. */
const ROW_FILLS: readonly FillName[] = ['page', 'surface', 'surfaceHover'];

export const PAIRS: readonly Pair[] = [
  ...TEXT_TIERS.flatMap((fg) => ROW_FILLS.map((bg) => ({ fg, bg, min: TEXT }))),
  { fg: 'accentText', bg: 'accentSoft', min: TEXT },
  { fg: 'successText', bg: 'successSoft', min: TEXT },
  { fg: 'warningText', bg: 'warningSoft', min: TEXT },
  { fg: 'dangerText', bg: 'dangerSoft', min: TEXT },
  { fg: 'onAccent', bg: 'accent', min: TEXT },
  { fg: 'onSuccess', bg: 'success', min: TEXT },
  { fg: 'onDanger', bg: 'danger', min: TEXT },
  { fg: 'borderStrong', bg: 'page', min: MARK },
  { fg: 'borderStrong', bg: 'surface', min: MARK },
  { fg: 'accentText', bg: 'controlThumb', min: MARK },
  ...ROW_FILLS.map((bg) => ({ fg: 'relation' as const, bg, min: MARK })),
];

export type Finding = Pair & { ratio: number };

function luminance(triple: string): number {
  const [r, g, b] = triple.split(' ').map((raw) => {
    const c = Number(raw) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio of two `R G B` triples, order-independent. */
export function contrastRatio(a: string, b: string): number {
  const [lighter, darker] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (lighter + 0.05) / (darker + 0.05);
}

/** The pairs of a whole palette that miss their floor. */
export function misses(p: Palette): Finding[] {
  return PAIRS.flatMap((pair) => {
    const ratio = contrastRatio(p[pair.fg], p[pair.bg]);
    return ratio < pair.min ? [{ ...pair, ratio }] : [];
  });
}

/** What the theme makes hard to read in `mode`. A pair the file leaves entirely
 *  to Classic is not its author's doing and is not reported. */
export function findings(theme: Theme, mode: Mode): Finding[] {
  const own = ownColors(theme, mode);
  return misses(palette(theme, mode)).filter((f) => f.fg in own || f.bg in own);
}

/** One finding per text, its worst: three lines about one colour say no more. */
export function worstPerText(all: readonly Finding[]): Finding[] {
  const worst = new Map<TextName, Finding>();
  for (const f of all) {
    const seen = worst.get(f.fg);
    if (seen === undefined || f.ratio / f.min < seen.ratio / seen.min) worst.set(f.fg, f);
  }
  return [...worst.values()];
}

/** A ratio for a sentence. Rounded DOWN: 4.49 must not read as the 4.5 it misses. */
export function shownRatio(ratio: number): string {
  return (Math.floor(ratio * 10) / 10).toFixed(1);
}
