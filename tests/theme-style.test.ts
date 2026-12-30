// Choosing a style: saved through the settings contract, taken back when it is
// refused, and never left on screen when it cannot be read.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { patch, list, save, remove } = vi.hoisted(() => ({
  patch: vi.fn(),
  list: vi.fn(),
  save: vi.fn(),
  remove: vi.fn(),
}));
vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    appSettingsGet: vi.fn(async () => ({ status: 'ok', data: { general: {} } })),
    appSettingsPatchGeneral: (p: unknown) => patch(p),
    themesList: () => list(),
    themeSave: (t: unknown, r: unknown, avoid: unknown) => save(t, r, avoid),
    themeDelete: (id: string) => remove(id),
  },
}));

import type { Theme } from '$lib/ipc/bindings';
import {
  __resetAppSettingsForTest,
  loadAppSettings,
  saveFailure,
} from '$lib/settings/app-settings.svelte';
import { __resetPaintForTest, paintMode } from '$lib/theme/paint';
import { themeState } from '$lib/theme/state.svelte';
import {
  __resetStyleForTest,
  addTheme,
  chooseStyle,
  deleteTheme,
  initStyle,
  keepPreview,
  loadThemes,
  PREVIEW_SECONDS,
  revertPreview,
  styleIssue,
  styleState,
} from '$lib/theme/style.svelte';
import { DEFAULT_STYLE } from '$lib/theme/styles';

const root = document.documentElement;
const accent = () => root.style.getPropertyValue('--accent');
const mirror = () => JSON.parse(localStorage.getItem('style') ?? 'null')?.value ?? null;
const shape = { corners: 'square', buttons: 'flat', heading_font: 'system' } as const;
const make = (over: Partial<Theme>): Theme => ({
  name: 'Forest',
  author: null,
  light: null,
  dark: null,
  shape: { ...shape },
  ...over,
});
/** Readable in both modes. */
const GOOD = make({ light: { accent: '#1f6b4f' } });
/** Unreadable in both. */
const BAD = make({ light: { textMuted: '#dddddd' }, dark: { textMuted: '#555555' } });
const entry = (id: string, theme: Theme | null) => ({
  id,
  theme,
  problem: theme === null ? { reason: 'not_a_theme' as const } : null,
});
const REFUSED = { status: 'error', error: { kind: 'io', path: 'app.json', details: 'locked' } };
const ok = <T>(data: T) => ({ status: 'ok', data });

beforeEach(async () => {
  vi.useFakeTimers();
  patch.mockReset().mockImplementation(async (p: object) => ok(p));
  list.mockReset().mockResolvedValue(ok([entry('good', GOOD), entry('bad', BAD)]));
  save.mockReset().mockResolvedValue(ok('new'));
  remove.mockReset().mockResolvedValue(ok(null));
  localStorage.clear();
  __resetPaintForTest();
  __resetStyleForTest();
  __resetAppSettingsForTest();
  await loadAppSettings();
  themeState.pref = 'light';
  paintMode('light');
  await initStyle(null);
  await loadThemes();
});
afterEach(() => vi.useRealTimers());

describe('choosing a style', () => {
  it('paints it, saves only the style, and records it for the next first paint', async () => {
    await chooseStyle('custom:good');
    expect(patch.mock.calls).toEqual([[{ style: 'custom:good' }]]);
    expect(accent()).toBe('31 107 79');
    expect(root.dataset.corners).toBe('square');
    expect(mirror()).toBe('custom:good');
    await chooseStyle('classic');
    expect(accent()).toBe('');
    expect(mirror()).toBe('classic');
  });

  it('takes it back when the save is refused, and says so', async () => {
    patch.mockResolvedValueOnce(REFUSED);
    await chooseStyle('custom:good');
    expect(styleState.choice).toBeNull();
    expect(accent()).toBe('');
    expect(mirror()).toBe(DEFAULT_STYLE);
    expect(saveFailure('style')).toContain('locked');
  });

  it('two picks refused in a row go back to what is saved, not to the first pick', async () => {
    patch.mockResolvedValue(REFUSED);
    await Promise.all([chooseStyle('custom:good'), chooseStyle('aurora')]);
    expect(styleState.choice).toBeNull();
    expect(root.dataset.style).toBe(DEFAULT_STYLE);
    expect(mirror()).toBe(DEFAULT_STYLE);
  });

  it('a stale failure does not undo a newer pick', async () => {
    patch.mockResolvedValueOnce(REFUSED);
    await Promise.all([chooseStyle('custom:good'), chooseStyle('classic')]);
    expect(styleState.choice).toBe('classic');
  });
});

describe('while the settings are unread', () => {
  const RECORD = JSON.stringify({
    value: 'custom:good',
    shape,
    tokens: { light: {}, dark: { '--accent': '9 9 9' } },
  });
  beforeEach(() => {
    __resetPaintForTest();
    __resetStyleForTest();
    // What theme-init.js left on the page.
    localStorage.setItem('style', RECORD);
    root.classList.add('dark');
    root.dataset.style = 'custom:good';
    root.style.setProperty('--accent', '9 9 9');
  });

  it('opening the panel leaves the page and the record alone', async () => {
    await loadThemes();
    expect(root.classList.contains('dark')).toBe(true);
    expect(root.dataset.style).toBe('custom:good');
    expect(accent()).toBe('9 9 9');
    expect(localStorage.getItem('style')).toBe(RECORD);
  });

  it('a refused pick goes back to the first-paint look', async () => {
    await loadThemes();
    patch.mockResolvedValue(REFUSED);
    await chooseStyle('classic');
    expect(root.classList.contains('dark')).toBe(true);
    expect(accent()).toBe('9 9 9');
    expect(localStorage.getItem('style')).toBe(RECORD);
    expect(styleState.choice).toBeUndefined();
  });
});

describe('a style that cannot be shown', () => {
  const start = async (choice: string) => {
    __resetPaintForTest();
    __resetStyleForTest();
    await initStyle(choice);
  };
  const LAST_LOOK = JSON.stringify({
    value: 'custom:bad-file',
    shape,
    tokens: { light: { '--accent': '9 9 9' }, dark: {} },
  });

  it('gone: the default is painted, the choice is kept', async () => {
    await start('custom:gone');
    expect(styleIssue()).toEqual({ kind: 'missing', id: 'gone' });
    expect(root.dataset.style).toBe(DEFAULT_STYLE);
    expect(styleState.choice).toBe('custom:gone');
    // Or every start would flash the colours of a theme that is not there.
    expect(mirror()).toBe(DEFAULT_STYLE);
    expect(patch).not.toHaveBeenCalled();
  });

  it('unreadable or an unreadable list: the last look stays, with the reason', async () => {
    list.mockResolvedValue(ok([entry('bad-file', null)]));
    localStorage.setItem('style', LAST_LOOK);
    await start('custom:bad-file');
    expect(styleIssue()).toMatchObject({ kind: 'unreadable', problem: { reason: 'not_a_theme' } });
    expect(accent()).toBe('9 9 9');
    list.mockResolvedValue(REFUSED);
    await start('custom:bad-file');
    expect(styleIssue()).toMatchObject({ kind: 'list_failed' });
    expect(accent()).toBe('9 9 9');
    expect(localStorage.getItem('style')).toBe(LAST_LOOK);
  });

  it("another style's last look is not borrowed", async () => {
    localStorage.setItem('style', LAST_LOOK);
    list.mockResolvedValue(REFUSED);
    await start('custom:other');
    expect(accent()).toBe('');
    expect(root.dataset.style).toBe(DEFAULT_STYLE);
  });

  it('a built-in this version does not have', async () => {
    await start('aurora');
    expect(styleIssue()).toEqual({ kind: 'unknown' });
    expect(root.dataset.style).toBe(DEFAULT_STYLE);
  });
});

describe('a theme that is hard to read', () => {
  const muted = () => root.style.getPropertyValue('--text-muted');
  const nothingWritten = () => {
    expect(patch).not.toHaveBeenCalled();
    expect(save).not.toHaveBeenCalled();
    expect(mirror()).toBe(DEFAULT_STYLE);
  };

  it('is shown first and goes back by itself', async () => {
    const done = chooseStyle('custom:bad');
    expect(muted()).toBe('221 221 221');
    nothingWritten();
    await vi.advanceTimersByTimeAsync((PREVIEW_SECONDS - 1) * 1000);
    expect(styleState.preview?.secondsLeft).toBe(1);
    await vi.advanceTimersByTimeAsync(1000);
    await done;
    expect(styleState.preview).toBeNull();
    expect(muted()).toBe('');
    expect(styleState.choice).toBeNull();
    nothingWritten();
  });

  it('is saved only after both modes were kept, the one on screen first', async () => {
    const done = chooseStyle('custom:bad');
    expect(styleState.preview?.modes).toEqual(['light', 'dark']);
    await vi.advanceTimersByTimeAsync(5000);
    keepPreview();
    expect(root.classList.contains('dark')).toBe(true);
    expect(styleState.preview?.secondsLeft).toBe(PREVIEW_SECONDS);
    nothingWritten();
    keepPreview();
    await done;
    expect(patch).toHaveBeenCalledWith({ style: 'custom:bad' });
    expect(styleState.preview).toBeNull();
    expect(root.classList.contains('dark')).toBe(false);
    expect(muted()).toBe('221 221 221');
    await vi.advanceTimersByTimeAsync(60_000);
    expect(styleState.choice).toBe('custom:bad');
  });

  it('no answer in the second mode goes back too', async () => {
    const done = chooseStyle('custom:bad');
    keepPreview();
    await vi.advanceTimersByTimeAsync(PREVIEW_SECONDS * 1000);
    await done;
    expect(root.classList.contains('dark')).toBe(false);
    nothingWritten();
  });

  it('a save refused after Keep brings the old look back', async () => {
    patch.mockResolvedValueOnce(REFUSED);
    const done = chooseStyle('custom:bad');
    keepPreview();
    keepPreview();
    await done;
    expect(muted()).toBe('');
    expect(styleState.preview).toBeNull();
    expect(mirror()).toBe(DEFAULT_STYLE);
    expect(saveFailure('style')).toContain('locked');
  });

  it('going back from an import adds nothing; adding without using asks nothing', async () => {
    const back = addTheme(BAD, { use: true, replace: null });
    revertPreview();
    expect(await back).toEqual({ kind: 'went_back' });
    nothingWritten();
    expect(await addTheme(BAD, { use: false, replace: null })).toEqual({ kind: 'added' });
    expect(save).toHaveBeenCalledTimes(1);
    expect(patch).not.toHaveBeenCalled();
  });

  it('replacing the style in use is previewed even without "use"', async () => {
    await chooseStyle('custom:good');
    const done = addTheme(BAD, { use: false, replace: 'good' });
    expect(styleState.preview).not.toBeNull();
    expect(save).not.toHaveBeenCalled();
    revertPreview();
    expect(await done).toEqual({ kind: 'went_back' });
    expect(accent()).toBe('31 107 79');
    expect(save).not.toHaveBeenCalled();
  });
});

describe('adding and deleting', () => {
  it('a readable theme is added and used at once', async () => {
    list.mockResolvedValue(ok([entry('new', GOOD)]));
    expect(await addTheme(GOOD, { use: true, replace: null })).toEqual({ kind: 'added' });
    expect(patch).toHaveBeenCalledWith({ style: 'custom:new' });
    expect(accent()).toBe('31 107 79');
  });

  it('a new file never takes the id a missing choice still names', async () => {
    await initStyle('custom:forest');
    await addTheme(BAD, { use: false, replace: null });
    expect(save).toHaveBeenCalledWith(BAD, null, 'forest');
  });

  it('a file that was not written changes nothing', async () => {
    save.mockResolvedValue(REFUSED);
    expect(await addTheme(GOOD, { use: true, replace: null })).toMatchObject({ kind: 'failed' });
    expect(patch).not.toHaveBeenCalled();
    expect(accent()).toBe('');
  });

  it('deleting the style in use goes to the default first, and not at all if that fails', async () => {
    await chooseStyle('custom:good');
    patch.mockClear();
    patch.mockResolvedValueOnce(REFUSED);
    await deleteTheme('good');
    expect(remove).not.toHaveBeenCalled();
    expect(styleState.choice).toBe('custom:good');
    await deleteTheme('good');
    expect(patch).toHaveBeenLastCalledWith({ style: null });
    expect(remove).toHaveBeenCalledWith('good');
    expect(root.dataset.style).toBe(DEFAULT_STYLE);
  });

  it('a delete that failed says why', async () => {
    remove.mockResolvedValue(REFUSED);
    expect(await deleteTheme('good')).toContain('locked');
    expect(patch).not.toHaveBeenCalled();
  });
});
