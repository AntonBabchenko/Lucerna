// Settings → Appearance → Style, driven the way a user does.
import { existsSync } from 'node:fs';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { patch, list, readFile, save, remove, pick, openUrl } = vi.hoisted(() => ({
  openUrl: vi.fn(),
  patch: vi.fn(),
  list: vi.fn(),
  readFile: vi.fn(),
  save: vi.fn(),
  remove: vi.fn(),
  pick: vi.fn(),
}));
vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    appSettingsGet: vi.fn(async () => ({ status: 'ok', data: { general: {} } })),
    appSettingsPatchGeneral: (p: unknown) => patch(p),
    themesList: () => list(),
    themeRead: (path: string) => readFile(path),
    themeSave: (t: unknown, r: unknown) => save(t, r),
    themeDelete: (id: string) => remove(id),
  },
}));
vi.mock('$lib/ui/safe-open', () => ({ openExternalHttps: (url: string) => openUrl(url) }));
vi.mock('$lib/theme/pick-theme-file', () => ({ pickThemeFile: () => pick() }));

import { locale } from '$lib/i18n';
import type { Theme } from '$lib/ipc/bindings';
import { __resetAppSettingsForTest, loadAppSettings } from '$lib/settings/app-settings.svelte';
import { __resetPaintForTest } from '$lib/theme/paint';
import StylePicker from '$lib/theme/StylePicker.svelte';
import StylePreviewDialog from '$lib/theme/StylePreviewDialog.svelte';
import { themeState } from '$lib/theme/state.svelte';
import { __resetStyleForTest, initStyle, revertPreview, styleState } from '$lib/theme/style.svelte';
import { DEFAULT_STYLE } from '$lib/theme/styles';

const theme = (name: string, over: Partial<Theme> = {}): Theme => ({
  name,
  author: 'Someone',
  light: { accent: '#1f6b4f' },
  dark: null,
  shape: { corners: 'square', buttons: 'flat', heading_font: 'system' },
  ...over,
});
const HARD = { light: { textMuted: '#dddddd' } };
const ok = <T>(data: T) => ({ status: 'ok', data });
const REFUSED = { status: 'error', error: { kind: 'io', path: 'x.json', details: 'locked' } };
const files = (...entries: [string, Theme | null][]) =>
  list.mockResolvedValue(
    ok(
      entries.map(([id, t]) => ({
        id,
        theme: t,
        problem: t ? null : { reason: 'bad_color', name: 'dark.accent', value: 'red' },
      })),
    ),
  );
const radio = (value: string) => screen.getByTestId<HTMLInputElement>(`style-${value}`);
const open = async (choice: string | null = null) => {
  await initStyle(choice);
  render(StylePicker);
  render(StylePreviewDialog);
  await waitFor(() => expect(styleState.list.kind).not.toBe('pending'));
};
const importing = async (t: Theme, unknown: string[] = []) => {
  pick.mockResolvedValue('C:/t.json');
  readFile.mockResolvedValue(ok({ theme: t, unknown }));
  await fireEvent.click(screen.getByTestId('style-import'));
  return screen.findByTestId('theme-import');
};

beforeEach(async () => {
  patch.mockReset().mockImplementation(async (p: object) => ok(p));
  save.mockReset().mockResolvedValue(ok('new'));
  remove.mockReset().mockResolvedValue(ok(null));
  readFile.mockReset();
  pick.mockReset();
  files(['forest', theme('Forest')]);
  localStorage.clear();
  __resetPaintForTest();
  __resetStyleForTest();
  __resetAppSettingsForTest();
  await loadAppSettings();
  themeState.pref = 'light';
});

describe('the list', () => {
  it('marks the default until something is chosen, and a pick is saved', async () => {
    await open();
    expect(radio(DEFAULT_STYLE).checked).toBe(true);
    const row = await screen.findByTestId('style-custom:forest');
    await fireEvent.click(row);
    await waitFor(() => expect(patch).toHaveBeenCalledWith({ style: 'custom:forest' }));
    expect(radio('custom:forest').checked).toBe(true);
    expect(radio(DEFAULT_STYLE).checked).toBe(false);
  });

  it('marks nothing while the saved choice is unknown', async () => {
    render(StylePicker);
    await screen.findByTestId('style-custom:forest');
    expect(radio(DEFAULT_STYLE).checked).toBe(false);
  });

  it('tells two themes with one name apart', async () => {
    files(['forest', theme('Forest')], ['forest-2', theme('Forest')]);
    await open();
    expect(await screen.findByText('Forest (forest-2)')).toBeTruthy();
  });

  it('goes back on Escape, and still counts down with Settings closed', async () => {
    files(['hard', theme('Hard', HARD)]);
    await initStyle(null);
    const panel = render(StylePicker);
    render(StylePreviewDialog);
    await fireEvent.click(await screen.findByTestId('style-custom:hard'));
    await screen.findByTestId('style-preview');
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByTestId('style-preview')).toBeNull());
    await fireEvent.click(screen.getByTestId('style-custom:hard'));
    await screen.findByTestId('style-preview');
    panel.unmount();
    const left = styleState.preview?.secondsLeft ?? 0;
    await waitFor(() => expect(styleState.preview?.secondsLeft).toBeLessThan(left), {
      timeout: 2500,
    });
    revertPreview();
    expect(patch).not.toHaveBeenCalled();
  });

  it('the second click of a double-click does not keep a mode nobody has seen', async () => {
    files(['hard', theme('Hard', { ...HARD, dark: { textMuted: '#444444' } })]);
    await open();
    await fireEvent.click(await screen.findByTestId('style-custom:hard'));
    await fireEvent.click(await screen.findByTestId('style-preview-keep'), { detail: 1 });
    await waitFor(() => expect(styleState.preview?.step).toBe(1));
    await fireEvent.click(screen.getByTestId('style-preview-keep'), { detail: 2 });
    expect(patch).not.toHaveBeenCalled();
    expect(styleState.preview?.step).toBe(1);
    revertPreview();
  });

  it.each([
    ['cancelled', null],
    ['answered with a file that is no theme', 'C:/t.json'],
  ])('gives the focus back when the file dialog is %s', async (_how, path) => {
    // The button is disabled while the dialog is open, and a browser drops the
    // focus of a disabled button; happy-dom does not, so do it here.
    pick.mockImplementation(async () => {
      (document.activeElement as HTMLElement).blur();
      return path;
    });
    readFile.mockResolvedValue(REFUSED);
    await open();
    const button = screen.getByTestId('style-import');
    button.focus();
    await fireEvent.click(button);
    await waitFor(() => expect(document.activeElement).toBe(button));
  });

  it('puts the mark back when the user goes back from a preview', async () => {
    files(['hard', theme('Hard', HARD)]);
    await open();
    await fireEvent.click(await screen.findByTestId('style-custom:hard'));
    await screen.findByTestId('style-preview');
    revertPreview();
    await waitFor(() => expect(radio(DEFAULT_STYLE).checked).toBe(true));
    expect(radio('custom:hard').checked).toBe(false);
    expect(patch).not.toHaveBeenCalled();
  });

  it('a damaged file keeps its row, says why, and can only be deleted', async () => {
    files(['broken', null]);
    await open();
    expect((await screen.findByTestId<HTMLInputElement>('style-custom:broken')).disabled).toBe(
      true,
    );
    expect(screen.getByText(/dark\.accent.*red/)).toBeTruthy();
    expect(screen.getByTestId('style-delete-broken')).toBeTruthy();
  });

  it('says that the chosen theme is gone, or that the list could not be read', async () => {
    await open('custom:lost');
    await waitFor(() =>
      expect(screen.getByTestId('style-issue').textContent).toContain('“lost” was not found'),
    );
    list.mockResolvedValue(REFUSED);
    await initStyle('custom:lost');
    await waitFor(() => expect(screen.getByTestId('style-issue').textContent).toContain('locked'));
  });
});

describe('the guide link', () => {
  afterEach(() => locale.set('en'));

  it.each([
    ['en', 'docs/THEMES.md'],
    ['ru', 'docs/THEMES.ru.md'],
    // No guide in this language: the English one, not a page that does not exist.
    ['zh-Hans', 'docs/THEMES.md'],
  ])('opens the guide in the language of the interface: %s', async (code, path) => {
    await open();
    await locale.set(code);
    await fireEvent.click(screen.getByTestId('style-guide'));
    expect(openUrl).toHaveBeenLastCalledWith(
      expect.stringMatching(new RegExp(`/blob/main/${path}$`)),
    );
    expect(existsSync(path)).toBe(true);
  });
});

describe('import', () => {
  it('says why a file is refused and opens nothing; a cancelled picker says nothing', async () => {
    await open();
    pick.mockResolvedValue(null);
    await fireEvent.click(screen.getByTestId('style-import'));
    expect(readFile).not.toHaveBeenCalled();
    pick.mockResolvedValue('C:/t.json');
    readFile.mockResolvedValue({
      status: 'error',
      error: { kind: 'theme_invalid', problem: { reason: 'not_a_theme' } },
    });
    await fireEvent.click(screen.getByTestId('style-import'));
    await waitFor(() =>
      expect(screen.getByTestId('style-import-error').textContent).toContain(
        "isn't a Lucerna theme",
      ),
    );
    expect(screen.queryByTestId('theme-import')).toBeNull();
  });

  it('names what is hard to read and what is not recognised', async () => {
    await open();
    await importing(theme('Hard', HARD), ['dark.halo']);
    expect(screen.getByTestId('theme-import-findings').textContent).toContain(
      'Muted text on a hovered row: contrast 1.2, should be at least 4.5',
    );
    expect(screen.getByTestId('theme-import-unknown').textContent).toContain('dark.halo');
  });

  it('stays open after going back, so the theme can be added without use', async () => {
    await open();
    await importing(theme('Hard', HARD));
    await fireEvent.click(screen.getByTestId('theme-import-add-use'));
    await fireEvent.click(await screen.findByTestId('style-preview-back'));
    await waitFor(() => expect(screen.queryByTestId('style-preview')).toBeNull());
    expect(save).not.toHaveBeenCalled();
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>('theme-import-add-only').disabled).toBe(false),
    );
    await waitFor(() =>
      expect(screen.getByTestId('theme-import').contains(document.activeElement)).toBe(true),
    );
    await fireEvent.click(screen.getByTestId('theme-import-add-only'));
    await waitFor(() => expect(screen.queryByTestId('theme-import')).toBeNull());
    expect(save).toHaveBeenCalledTimes(1);
    expect(patch).not.toHaveBeenCalled();
  });

  it('a taken name asks: replace by default, or keep both', async () => {
    await open();
    await importing(theme('forest'));
    await fireEvent.click(screen.getByTestId('theme-import-both'));
    await fireEvent.click(screen.getByTestId('theme-import-replace'));
    await fireEvent.click(screen.getByTestId('theme-import-add-only'));
    await waitFor(() => expect(save.mock.calls[0]?.[1]).toBe('forest'));
    await waitFor(() => expect(screen.queryByTestId('theme-import')).toBeNull());
    await importing(theme('forest'));
    await fireEvent.click(screen.getByTestId('theme-import-both'));
    await fireEvent.click(screen.getByTestId('theme-import-add-only'));
    await waitFor(() => expect(save.mock.calls[1]?.[1]).toBeNull());
  });

  it('replacing the theme in use offers only that', async () => {
    await open('custom:forest');
    await importing(theme('Forest'));
    expect(screen.queryByTestId('theme-import-add-only')).toBeNull();
    expect(screen.getByTestId('theme-import-add-use').textContent).toContain('Replace');
  });

  it('a failed save is said in the dialog, which stays', async () => {
    save.mockResolvedValue(REFUSED);
    await open();
    await importing(theme('New'));
    await fireEvent.click(screen.getByTestId('theme-import-add-use'));
    await waitFor(() =>
      expect(screen.getByTestId('theme-import-error').textContent).toContain('locked'),
    );
  });
});

describe('delete', () => {
  it('asks once, with Cancel focused, and keeps the row when it fails', async () => {
    await open();
    remove.mockResolvedValueOnce(REFUSED);
    await fireEvent.click(await screen.findByTestId('style-delete-forest'));
    await waitFor(() => expect(document.activeElement?.textContent).toContain('Cancel'));
    await fireEvent.click(screen.getByTestId('style-delete-confirm'));
    await screen.findByText(/locked/);
    files();
    await fireEvent.click(screen.getByTestId('style-delete-confirm'));
    await waitFor(() => expect(screen.queryByTestId('style-custom:forest')).toBeNull());
    expect(screen.queryByTestId('style-delete-confirm')).toBeNull();
    expect(remove).toHaveBeenCalledTimes(2);
  });
});
