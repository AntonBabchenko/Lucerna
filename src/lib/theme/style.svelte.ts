// The style half of the look: which one is chosen, which themes the user added,
// and the preview that lets a hard-to-read theme be backed out of.
//
//   styleState.choice — null (never chosen: Lucerna's default), a built-in id,
//                       or `custom:<id>`; what app.json holds. undefined
//                       until the settings have been read: nothing is painted
//                       or recorded on a guess.
//
// Mode (light / dark) is state.svelte.ts; both paint through paint.ts.
import { commands, type Theme, type ThemeEntry, type ThemeProblem } from '$lib/ipc/bindings';
import { describeStoreError, formatError } from '$lib/ipc/format-error';
import { patchGeneral } from '$lib/settings/app-settings.svelte';
import { findings } from './contrast';
import { paintPreview, paintStyle, readMirror, type StylePaint, writeMirror } from './paint';
import { resolvedTheme } from './state.svelte';
import { builtIn, customId, customValue, DEFAULT_STYLE, defaultBuiltIn } from './styles';
import { MODES, type Mode, tokenValues } from './tokens';

export type StyleChoice = string | null;
type List =
  | { kind: 'pending' }
  | { kind: 'ok'; entries: ThemeEntry[] }
  | { kind: 'failed'; error: string };

/** Why the page does not wear the chosen style. The choice itself is kept. */
export type StyleIssue =
  /** A built-in this version does not have (a newer Lucerna's, or a retired one). */
  | { kind: 'unknown' }
  /** The theme's file is gone. */
  | { kind: 'missing'; id: string }
  | { kind: 'unreadable'; id: string; problem: ThemeProblem }
  | { kind: 'list_failed'; error: string };

export type StylePreview = {
  theme: Theme;
  /** The modes with hard-to-read colours; each is shown and confirmed in turn. */
  modes: Mode[];
  step: number;
  secondsLeft: number;
  /** Every mode was kept and the choice is being saved. */
  busy: boolean;
};

export const PREVIEW_SECONDS = 15;

export const styleState = $state<{
  choice: StyleChoice | undefined;
  list: List;
  preview: StylePreview | null;
}>({ choice: undefined, list: { kind: 'pending' }, preview: null });

/** The last choice app.json is known to hold: where a refused save goes back to. */
let saved: StyleChoice | undefined;

function paintOf(value: string, theme: Theme): StylePaint {
  return {
    value,
    shape: { ...theme.shape },
    tokens: { light: tokenValues(theme, 'light'), dark: tokenValues(theme, 'dark') },
  };
}
function builtInPaint(id: string): StylePaint | null {
  const b = builtIn(id);
  return b === undefined ? null : { value: b.id, shape: b.shape, tokens: null };
}
function defaultPaint(): StylePaint {
  const b = defaultBuiltIn();
  return { value: b.id, shape: b.shape, tokens: null };
}

/** What to paint for the current choice, and what is wrong with it if anything.
 *  Null while the choice or the themes are still being read: the first paint stays. */
function resolveChoice(): { paint: StylePaint; issue: StyleIssue | null } | null {
  if (styleState.choice === undefined) return null;
  const value = styleState.choice ?? DEFAULT_STYLE;
  const id = customId(value);
  if (id === null) {
    const paint = builtInPaint(value);
    return paint ? { paint, issue: null } : { paint: defaultPaint(), issue: { kind: 'unknown' } };
  }
  const { list } = styleState;
  if (list.kind === 'pending') return null;
  // "Could not read it" keeps the look the user last had; "it is gone" does not.
  const lastLook = (): StylePaint => {
    const mirror = readMirror();
    return mirror?.value === value ? mirror : defaultPaint();
  };
  if (list.kind === 'failed') {
    return { paint: lastLook(), issue: { kind: 'list_failed', error: list.error } };
  }
  const entry = list.entries.find((e) => e.id === id);
  if (entry === undefined) return { paint: defaultPaint(), issue: { kind: 'missing', id } };
  if (entry.theme === null) {
    const problem = entry.problem ?? { reason: 'not_a_theme' };
    return { paint: lastLook(), issue: { kind: 'unreadable', id, problem } };
  }
  return { paint: paintOf(value, entry.theme), issue: null };
}

/** Reactive: why the chosen style is not on screen, or null. */
export function styleIssue(): StyleIssue | null {
  return resolveChoice()?.issue ?? null;
}

/** The value the picker marks: the saved choice, or the default it stands for.
 *  Null while it is unknown, which marks nothing. */
export function chosenValue(): string | null {
  return styleState.choice === undefined ? null : (styleState.choice ?? DEFAULT_STYLE);
}

function paintChoice(record: boolean): void {
  const r = resolveChoice();
  if (r === null) return;
  paintStyle(r.paint);
  // The next start begins with this look. One that only could not be READ this time
  // keeps its record; a theme that is gone must not flash its colours at every start.
  const unread = r.issue?.kind === 'unreadable' || r.issue?.kind === 'list_failed';
  if (record && !unread) writeMirror(r.paint);
}

export async function loadThemes(): Promise<void> {
  try {
    const r = await commands.themesList();
    styleState.list =
      r.status === 'ok'
        ? { kind: 'ok', entries: r.data }
        : { kind: 'failed', error: formatError(r.error) };
  } catch (e) {
    styleState.list = { kind: 'failed', error: describeStoreError(e) };
  }
  paintChoice(true);
}

/** Called with the persisted choice once the settings are read; safe to repeat. */
export async function initStyle(choice: StyleChoice): Promise<void> {
  saved = choice;
  styleState.choice = choice;
  paintChoice(true);
  // Only an imported style needs the files now; the panel reads them on open.
  if (choice !== null && customId(choice) !== null) await loadThemes();
}

/** Save a choice, showing it at once. Refused, it goes back to what is saved — not
 *  to the pick before it, which may have been refused too. A newer pick is never
 *  rolled back by an older one. */
async function saveChoice(next: StyleChoice): Promise<boolean> {
  styleState.choice = next;
  paintChoice(false);
  const r = await patchGeneral({ style: next });
  if (r.ok) saved = next;
  if (styleState.choice !== next) return r.ok;
  if (!r.ok) styleState.choice = saved;
  // Still unknown what is saved: back to what the first paint showed.
  if (styleState.choice === undefined) paintStyle(readMirror() ?? defaultPaint());
  else paintChoice(true);
  return r.ok;
}

// ── Preview ─────────────────────────────────────────────────────────────────
// Nothing is written until every shown mode is kept, and no answer means no. The
// state lives here, not in the dialog that asked, so closing Settings or
// switching its tab cannot leave a preview on screen without its countdown.

let settle: ((kept: boolean) => void) | null = null;
let ticker: ReturnType<typeof setInterval> | null = null;

function stopTicker(): void {
  if (ticker !== null) clearInterval(ticker);
  ticker = null;
}
function showStep(theme: Theme, mode: Mode): void {
  paintPreview({ style: paintOf('custom:', theme), mode });
  stopTicker();
  ticker = setInterval(() => {
    const p = styleState.preview;
    if (p === null) return stopTicker();
    p.secondsLeft -= 1;
    if (p.secondsLeft <= 0) revertPreview();
  }, 1000);
}
function finish(kept: boolean): void {
  stopTicker();
  const done = settle;
  settle = null;
  done?.(kept);
}

/** Take the preview off. After a save the chosen style is already underneath. */
function endPreview(): void {
  stopTicker();
  styleState.preview = null;
  paintPreview(null);
}

export function revertPreview(): void {
  if (styleState.preview === null || styleState.preview.busy) return;
  endPreview();
  finish(false);
}

export function keepPreview(): void {
  const p = styleState.preview;
  if (p === null || p.busy) return;
  if (p.step + 1 < p.modes.length) {
    p.step += 1;
    p.secondsLeft = PREVIEW_SECONDS;
    showStep(p.theme, p.modes[p.step]);
    return;
  }
  p.busy = true;
  finish(true);
}

export function riskyModes(theme: Theme): Mode[] {
  return MODES.filter((m) => findings(theme, m).length > 0);
}

/** Run `commit` — at once for a readable theme, after "Keep" for one that is not.
 *  Resolves false when the user went back; then nothing was written. */
async function whenReadable(theme: Theme, commit: () => Promise<void>): Promise<boolean> {
  if (styleState.preview !== null) return false;
  const risky = riskyModes(theme);
  if (risky.length > 0) {
    const now = resolvedTheme();
    // The mode on screen first: the switch to the other one is then a clear step.
    const modes = [...risky].sort((a, b) => Number(b === now) - Number(a === now));
    const kept = await new Promise<boolean>((resolve) => {
      settle = resolve;
      styleState.preview = {
        theme,
        modes,
        step: 0,
        secondsLeft: PREVIEW_SECONDS,
        busy: false,
      };
      showStep(theme, modes[0]);
    });
    if (!kept) return false;
  }
  try {
    await commit();
  } finally {
    if (risky.length > 0) endPreview();
  }
  return true;
}

// ── Actions ─────────────────────────────────────────────────────────────────

/** The user picked a style in Settings. */
export async function chooseStyle(value: string): Promise<void> {
  if (styleState.preview !== null) return;
  const id = customId(value);
  const { list } = styleState;
  const theme =
    id !== null && list.kind === 'ok' ? list.entries.find((e) => e.id === id)?.theme : null;
  const save = async () => {
    await saveChoice(value);
  };
  if (theme) await whenReadable(theme, save);
  else if (id === null) await save();
}

export type AddOutcome =
  | { kind: 'added' }
  | { kind: 'went_back' }
  | { kind: 'failed'; error: string };

/** Whether adding `theme` over `replace` changes what is on screen, wanted or not. */
export function replacesTheOneInUse(replace: string | null): boolean {
  return replace !== null && styleState.choice === customValue(replace);
}

/** Keep an imported theme and, with `use`, switch to it. */
export async function addTheme(
  theme: Theme,
  opts: { use: boolean; replace: string | null },
): Promise<AddOutcome> {
  let outcome: AddOutcome = { kind: 'added' };
  const use = opts.use || replacesTheOneInUse(opts.replace);
  // A saved choice may name a file that is gone. A new theme must not become that
  // choice by getting its id: it would be on screen unasked, and unpreviewed.
  const avoid = opts.replace === null ? customId(styleState.choice ?? '') : null;
  const commit = async () => {
    let id: string;
    try {
      const r = await commands.themeSave(theme, opts.replace, avoid);
      if (r.status === 'error') {
        outcome = { kind: 'failed', error: formatError(r.error) };
        return;
      }
      id = r.data;
    } catch (e) {
      outcome = { kind: 'failed', error: describeStoreError(e) };
      return;
    }
    await loadThemes();
    // A refused save leaves the theme added and says so beside the picker.
    if (use) await saveChoice(customValue(id));
  };
  if (!use) await commit();
  else if (!(await whenReadable(theme, commit))) return { kind: 'went_back' };
  return outcome;
}

/** Move a theme to the recycle bin. Returns why not, or null when done. */
export async function deleteTheme(id: string): Promise<string | null> {
  if (styleState.choice === customValue(id) && !(await saveChoice(null))) {
    // The panel already says the choice was not saved; the file stays with it.
    return null;
  }
  let error: string | null = null;
  try {
    const r = await commands.themeDelete(id);
    if (r.status === 'error') error = formatError(r.error);
  } catch (e) {
    error = describeStoreError(e);
  }
  await loadThemes();
  return error;
}

export function __resetStyleForTest(): void {
  stopTicker();
  settle = null;
  saved = undefined;
  styleState.choice = undefined;
  styleState.list = { kind: 'pending' };
  styleState.preview = null;
}
