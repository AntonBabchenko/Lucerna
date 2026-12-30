// The looks Lucerna ships. Each is a pair of CSS blocks in src/app.css
// (`:root[data-style='id']` and its `.dark`), except Classic, which is the plain
// `:root` / `.dark`. Imported themes are not here: `custom:<file id>`.
import type { TranslationKey } from '$lib/i18n/keys.generated';
import type { ThemeShape } from './paint';
import { SKIN_PALETTES, type SkinId } from './skins';
import { classicPalette, type Mode, type Palette } from './tokens';

export const CLASSIC = 'classic';
export const CLASSIC_SHAPE: ThemeShape = {
  corners: 'rounded',
  buttons: 'flat',
  heading_font: 'system',
};

export type BuiltIn = {
  id: string;
  labelKey: TranslationKey;
  shape: ThemeShape;
  /** Its colours as app.css declares them, for the picker's strip and the contrast test. */
  palette: (mode: Mode) => Palette;
};
function skin(id: SkinId, labelKey: TranslationKey, shape: ThemeShape): BuiltIn {
  return { id, labelKey, shape, palette: (mode) => SKIN_PALETTES[id][mode] };
}
const BLOCKY: ThemeShape = { corners: 'square', buttons: 'raised', heading_font: 'pixel' };

export const BUILT_INS: readonly BuiltIn[] = [
  skin('daynight', 'settings.general.appearance.style.daynight', BLOCKY),
  skin('forged', 'settings.general.appearance.style.forged', BLOCKY),
  skin('bench', 'settings.general.appearance.style.bench', BLOCKY),
  skin('cart', 'settings.general.appearance.style.cart', {
    corners: 'rounded',
    buttons: 'flat',
    heading_font: 'pixel',
  }),
  {
    id: CLASSIC,
    labelKey: 'settings.general.appearance.style.classic',
    shape: CLASSIC_SHAPE,
    palette: classicPalette,
  },
];

/** What everyone who never chose a style sees. static/theme-init.js carries the
 *  same id and shape for the first paint (tests/theme-paint.test.ts). */
export const DEFAULT_STYLE: string = 'daynight';

/** The release that made DEFAULT_STYLE the default, which is the one that
 *  announces it (style-notice.ts). Null while the default is Classic: nothing
 *  changed, so there is nothing to announce. */
export const DEFAULT_STYLE_SINCE: string | null = '0.30.0';

const CUSTOM_PREFIX = 'custom:';
export function customValue(id: string): string {
  return `${CUSTOM_PREFIX}${id}`;
}
/** The imported theme a saved choice names, or null for a built-in. */
export function customId(value: string): string | null {
  return value.startsWith(CUSTOM_PREFIX) ? value.slice(CUSTOM_PREFIX.length) : null;
}

export function builtIn(id: string): BuiltIn | undefined {
  return BUILT_INS.find((b) => b.id === id);
}
export function defaultBuiltIn(): BuiltIn {
  return builtIn(DEFAULT_STYLE) ?? BUILT_INS[0];
}
