// The only code that dresses <html>: the .dark class, the style's attributes and
// an imported style's inline tokens. The mode store (state.svelte.ts) and the
// style store (style.svelte.ts) both paint through here, so neither can be
// applied without the other.
//
// static/theme-init.js does the same before the first paint, from the mirror
// this module writes to localStorage. Keep the two in step
// (tests/theme-paint.test.ts runs it against this file).
import type { Mode, TokenValues } from './tokens';
import { PAINTED_TOKENS } from './tokens';

export type ThemeShape = {
  corners: 'rounded' | 'square';
  buttons: 'flat' | 'raised';
  heading_font: 'system' | 'pixel';
};

/** Everything needed to paint a style in either mode. */
export type StylePaint = {
  /** The choice this paints: a built-in id or `custom:<id>`. */
  value: string;
  shape: ThemeShape;
  /** Inline tokens per mode; null for a built-in, whose colours are CSS. */
  tokens: Record<Mode, TokenValues> | null;
};

const MIRROR_KEY = 'style';

// Null likewise until a mode is known: apply() then takes the one on the page.
let mode: Mode | null = null;
// Null until something here paints: the first-paint script has dressed the page
// already, and undressing it before the settings are read would flash.
let style: StylePaint | null = null;
let preview: { style: StylePaint; mode: Mode } | null = null;

function apply(): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  mode ??= root.classList.contains('dark') ? 'dark' : 'light';
  const shownMode = preview?.mode ?? mode;
  root.classList.toggle('dark', shownMode === 'dark');
  const shown = preview?.style ?? style;
  if (shown === null) return;
  root.dataset.style = shown.value;
  root.dataset.corners = shown.shape.corners;
  root.dataset.buttons = shown.shape.buttons;
  root.dataset.headingFont = shown.shape.heading_font;
  const values = shown.tokens?.[shownMode] ?? {};
  for (const token of PAINTED_TOKENS) {
    const value = values[token];
    if (value === undefined) root.style.removeProperty(token);
    else root.style.setProperty(token, value);
  }
}

export function paintMode(next: Mode): void {
  // The page still wears the first-paint style: take it from the mirror, so a
  // mode change before the style store starts repaints its tokens too.
  style ??= readMirror();
  mode = next;
  apply();
}

export function paintStyle(next: StylePaint): void {
  style = next;
  apply();
}

/** Show a style, in one mode, over the current one; null takes it off again. */
export function paintPreview(next: { style: StylePaint; mode: Mode } | null): void {
  preview = next;
  apply();
}

export function writeMirror(paint: StylePaint): void {
  try {
    localStorage.setItem(MIRROR_KEY, JSON.stringify(paint));
  } catch (_) {
    /* No storage: the next first paint is the default, corrected once the settings load. */
  }
}

/** The style the last session ended with, or null when none is recorded. */
export function readMirror(): StylePaint | null {
  try {
    const raw = localStorage.getItem(MIRROR_KEY);
    const parsed = raw === null ? null : (JSON.parse(raw) as Partial<StylePaint> | null);
    if (typeof parsed?.value !== 'string' || !parsed.shape) return null;
    return { value: parsed.value, shape: parsed.shape, tokens: parsed.tokens ?? null };
  } catch (_) {
    return null; /* Unreadable or not ours: the same as none; it is rewritten after the load. */
  }
}

export function __resetPaintForTest(): void {
  mode = null;
  style = null;
  preview = null;
  const root = document.documentElement;
  root.removeAttribute('style');
  root.classList.remove('dark');
  for (const key of ['style', 'corners', 'buttons', 'headingFont']) delete root.dataset[key];
}
