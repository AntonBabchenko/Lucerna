// The public colour names of a theme file, the token each one paints, and what
// Classic paints it with. The names are a contract with every theme people have
// made (docs/THEMES.md); the tokens are ours to rename — only this table moves.
//
// The Classic values repeat src/app.css because a theme's missing colours have
// to be known here, for its contrast and its preview, without touching the page.
// tests/theme-tokens.test.ts holds the two together.
import type { Theme } from '$lib/ipc/bindings';

export type Mode = 'light' | 'dark';
export const MODES: readonly Mode[] = ['light', 'dark'];

/** name: [token, Classic light, Classic dark] — values as app.css spells them. */
const TABLE = {
  page: ['--bg-base', '250 250 250', '23 23 23'],
  surface: ['--bg-surface', '255 255 255', '38 38 38'],
  surfaceHover: ['--bg-subtle', '245 245 245', '64 64 64'],
  surfaceMuted: ['--bg-muted', '229 229 229', '82 82 91'],
  controlTrack: ['--control-track', '229 229 229', '23 23 23'],
  controlThumb: ['--control-thumb', '255 255 255', '64 64 64'],
  text: ['--text-primary', '23 23 23', '245 245 245'],
  textSecondary: ['--text-secondary', '64 64 64', '212 212 212'],
  textMuted: ['--text-muted', '107 107 107', '175 175 175'],
  border: ['--border-subtle', '229 229 229', '64 64 64'],
  borderEmphasis: ['--border-emphasis', '212 212 212', '115 115 115'],
  borderStrong: ['--border-strong', '115 115 115', '115 115 115'],
  focusRing: ['--focus-ring', '37 99 235', '59 130 246'],
  accent: ['--accent', '37 99 235', '59 130 246'],
  onAccent: ['--on-accent', '255 255 255', '255 255 255'],
  accentText: ['--accent-text', '37 99 235', '147 197 253'],
  accentSoft: ['--accent-soft', '239 246 255', '30 58 138'],
  success: ['--success', '22 163 74', '34 197 94'],
  onSuccess: ['--on-success', '255 255 255', '255 255 255'],
  successText: ['--success-text', '22 101 52', '74 222 128'],
  successSoft: ['--success-bg', '240 253 244', '20 83 45'],
  danger: ['--danger', '220 38 38', '239 68 68'],
  onDanger: ['--on-danger', '255 255 255', '255 255 255'],
  dangerText: ['--danger-text', '185 28 28', '255 145 145'],
  dangerSoft: ['--danger-bg', '254 242 242', '127 29 29'],
  warningText: ['--warning-text', '146 64 14', '252 211 77'],
  warningSoft: ['--warning-bg', '255 251 235', '120 53 15'],
  relation: ['--relation-by', '124 58 237', '167 139 250'],
} as const satisfies Record<string, readonly [`--${string}`, string, string]>;

export type ColorName = keyof typeof TABLE;
export const COLOR_NAMES = Object.keys(TABLE) as ColorName[];
/** Every public colour, as an `R G B` triple. */
export type Palette = Record<ColorName, string>;
/** CSS custom property → `R G B` triple. */
export type TokenValues = Record<string, string>;

export function tokenOf(name: ColorName): string {
  return TABLE[name][0];
}

export function classicPalette(mode: Mode): Palette {
  const at = mode === 'light' ? 1 : 2;
  return Object.fromEntries(COLOR_NAMES.map((n) => [n, TABLE[n][at]])) as Palette;
}

/** `#rrggbb` → `R G B`. The backend has already checked the spelling. */
function triple(hex: string): string {
  const n = Number.parseInt(hex.slice(1), 16);
  return `${(n >> 16) & 255} ${(n >> 8) & 255} ${n & 255}`;
}

/** The colours the file itself sets for `mode`. */
export function ownColors(theme: Theme, mode: Mode): Partial<Palette> {
  const own: Partial<Palette> = {};
  const listed: Partial<Record<string, string>> = theme[mode] ?? {};
  for (const name of COLOR_NAMES) {
    const hex = listed[name];
    if (hex !== undefined) own[name] = triple(hex);
  }
  // The ring follows the accent unless the file says otherwise, as in Classic.
  if (own.accent !== undefined && own.focusRing === undefined) own.focusRing = own.accent;
  return own;
}

/** What `mode` looks like under the theme: its own colours over Classic's. */
export function palette(theme: Theme, mode: Mode): Palette {
  return { ...classicPalette(mode), ...ownColors(theme, mode) };
}

/** Tokens no public name sets directly. */
const DERIVED: readonly (readonly [token: string, from: ColorName])[] = [
  ['--text-placeholder', 'textMuted'],
  ['--prose-link', 'accentText'],
  ['--success-muted', 'success'],
];

/** The inline tokens for `mode`. Empty when the theme leaves the mode alone, so
 *  Classic's own stylesheet values show through. */
export function tokenValues(theme: Theme, mode: Mode): TokenValues {
  const own = ownColors(theme, mode);
  const out: TokenValues = {};
  for (const name of COLOR_NAMES) {
    const value = own[name];
    if (value !== undefined) out[tokenOf(name)] = value;
  }
  for (const [token, from] of DERIVED) {
    const value = own[from];
    if (value !== undefined) out[token] = value;
  }
  return out;
}

/** All of Classic for `mode`, as inline tokens: for the one surface that has to be
 *  readable whatever is being tried on (StylePreviewDialog). */
export function classicTokens(mode: Mode): TokenValues {
  const p = classicPalette(mode);
  return Object.fromEntries([
    ...COLOR_NAMES.map((name) => [tokenOf(name), p[name]]),
    ...DERIVED.map(([token, from]) => [token, p[from]]),
  ]);
}

/** Every token an imported style may have set, for taking them off again. */
export const PAINTED_TOKENS: readonly string[] = [
  ...COLOR_NAMES.map(tokenOf),
  ...DERIVED.map(([token]) => token),
];
