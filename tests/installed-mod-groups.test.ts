import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

// Three mods of a pack, one library, and one added by the user.
const mk = (n: string, o: Record<string, unknown> = {}) => ({
  filename: `${n}.jar`,
  sha1: n,
  source: 'modrinth',
  project_id: `p-${n}`,
  version_id: 'v',
  name: n,
  version_number: '1.0',
  installed_at: '2026-01-01T00:00:00Z',
  enabled: true,
  enrich_attempted: true,
  requires: [],
  ...o,
});
const api = vi.hoisted(() => {
  const ok = (data: unknown) => Promise.resolve({ status: 'ok', data });
  return {
    modsListInstalled: vi.fn(),
    modsPackOriginSummary: vi.fn(() => ok({ project_name: 'Big Pack', mod_shas: [] })),
    modsEnrichPackMods: vi.fn(() => ok(0)),
    modsLastUpdateCheck: vi.fn(() => ok(null)),
    modsListHolds: vi.fn(() => ok([])),
    modsCheckUpdates: vi.fn(() => ok([])),
    modsGetCurseforgeKeyStatus: vi.fn(() => ok('set')),
    modsDependencyGraph: vi.fn(() => ok({ roots: [] })),
    instanceDependencyPreflight: vi.fn(() => ok({ violations: [] })),
    scanInstanceModCompat: vi.fn(() => ok([])),
    checkInstanceModCompat: vi.fn(() => ok([])),
    modsProjects: vi.fn((_s: string, ids: string[]) =>
      ok(
        ids.map((id) => ({
          source: 'modrinth',
          project_id: id,
          slug: id,
          name: id.slice(2),
          summary: '',
          icon_url: null,
          downloads: 1,
          author: 'x',
          updated_at: null,
          library: id === 'p-Lib',
        })),
      ),
    ),
    modsLearnCrossIds: vi.fn(() => ok(0)),
    modsCrossAliases: vi.fn(() => ok([])),
    modsGroupsExist: vi.fn(),
    modsGroupsView: vi.fn(),
    modsGroupAssign: vi.fn(),
    modsGroupRename: vi.fn(),
    modsGroupMove: vi.fn(),
    modsGroupDelete: vi.fn(),
  };
});
const listeners = vi.hoisted((): Record<string, ((e: unknown) => void)[]> => ({}));
const ops = vi.hoisted(() => ({
  enableMods: vi.fn(),
  disableMods: vi.fn(),
  uninstallMods: vi.fn(),
}));
vi.mock('$lib/ipc/bindings', () => ({
  commands: api,
  events: new Proxy(
    {},
    {
      get: (_t, name: string) => ({
        listen: (cb: (e: unknown) => void) => {
          listeners[name] = [...(listeners[name] ?? []), cb];
          return Promise.resolve(() => {});
        },
      }),
    },
  ),
}));
vi.mock('$lib/mods/mod-ops.svelte', async (orig) => ({ ...(await orig<object>()), ...ops }));

import { browserPrefs } from '$lib/mods/browser-prefs.svelte';
import InstalledModsView from '$lib/mods/installed/InstalledModsView.svelte';

const ok = (data: unknown) => ({ status: 'ok', data });
const base = { groups: [], has_pack: true, from_pack: ['A', 'B', 'C', 'Lib'], needed: ['Lib'] };
const withGroups = (...groups: [string, string, string[]][]) => ({
  ...base,
  groups: groups.map(([id, name, shas]) => ({ id, name, shas })),
});

// «Header» for a section, the name for a mod, in the order on the screen.
const shown = () =>
  [
    ...screen
      .getByTestId('installed-list')
      .querySelectorAll<HTMLElement>('[data-mod-section], [data-mod-row]'),
  ].map((el) =>
    el.dataset.modSection
      ? `[${el.querySelector('[data-section-title]')?.textContent?.trim()}: ${within(el).getByTestId('mod-section-count').textContent}]`
      : el.dataset.modRow?.replace('modrinth:p-', ''),
  );
const open = async () => {
  render(InstalledModsView, { props: { instanceId: 'i', mcVersion: '1.20.1', loader: 'fabric' } });
  await waitFor(() => expect(screen.getByTestId('installed-list')).toBeTruthy());
};
const sectionsShown = () =>
  waitFor(() => expect(document.querySelector('[data-mod-section]')).not.toBeNull());
const header = (key: string) =>
  within(document.querySelector<HTMLElement>(`[data-mod-section="${key}"]`) as HTMLElement);
const rowMenu = async (name: string) => {
  const row = document.querySelector(`[data-mod-row="modrinth:p-${name}"]`) as HTMLElement;
  await fireEvent.contextMenu(row.querySelector('[data-testid="card-list-row"]') ?? row);
};

describe('the installed list in groups', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.clearAllMocks();
    for (const name of Object.keys(listeners)) delete listeners[name];
    browserPrefs.installedPageSize = 50;
    api.modsListInstalled.mockResolvedValue(
      ok([mk('A'), mk('B', { enabled: false }), mk('C'), mk('Lib'), mk('Own')]),
    );
    api.modsGroupsExist.mockResolvedValue(ok(false));
    api.modsGroupsView.mockResolvedValue(ok(base));
    ops.enableMods.mockResolvedValue('applied');
    ops.disableMods.mockResolvedValue('applied');
  });

  it('stays a plain list until the user asks, then falls into sections', async () => {
    await open();
    expect(shown()).toEqual(['A', 'B', 'C', 'Lib', 'Own']);
    expect(api.modsGroupsView).not.toHaveBeenCalled();
    await rowMenu('A');
    expect(screen.queryByText('Group…')).toBeNull();
    await fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });

    const button = screen.getByTestId('installed-groups-toggle');
    expect(button.getAttribute('aria-pressed')).toBe('false');
    await fireEvent.click(button);
    await sectionsShown();
    expect(button.getAttribute('aria-pressed')).toBe('true');
    expect(shown()).toEqual([
      '[Added to the pack: 1]',
      'Own',
      '[From the pack: 3 · 1 disabled]',
      'A',
      'B',
      'C',
      '[Libraries: 1]',
      'Lib',
    ]);
    await fireEvent.click(button);
    expect(shown()).toEqual(['A', 'B', 'C', 'Lib', 'Own']);
  });

  it('closes a section, and opens it while a search looks inside', async () => {
    api.modsGroupsExist.mockResolvedValue(ok(true));
    await open();
    await sectionsShown();
    const title = header('pack').getByRole('button', { name: 'From the pack' });
    title.focus();
    await fireEvent.click(title);
    expect(shown()).toEqual([
      '[Added to the pack: 1]',
      'Own',
      '[From the pack: 3 · 1 disabled]',
      '[Libraries: 1]',
      'Lib',
    ]);
    expect(title.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(title);

    await fireEvent.input(screen.getByRole('searchbox'), { target: { value: 'c' } });
    await waitFor(() => expect(shown()).toEqual(['[From the pack: 1 of 3 · 1 disabled]', 'C']));
    expect(header('pack').queryByRole('button', { name: 'From the pack' })).toBeNull();
    await fireEvent.input(screen.getByRole('searchbox'), { target: { value: '' } });
    await waitFor(() => expect(shown()).toHaveLength(5));
  });

  it('follows a closed section to the page its header is on', async () => {
    browserPrefs.installedPageSize = 20;
    const thirty = (of: string) =>
      Array.from({ length: 30 }, (_, i) => mk(`${of}${String(i).padStart(2, '0')}`));
    const mine = thirty('G');
    const pack = thirty('P');
    api.modsListInstalled.mockResolvedValue(ok([...mine, ...pack]));
    api.modsGroupsExist.mockResolvedValue(ok(true));
    api.modsGroupsView.mockResolvedValue(
      ok({
        ...base,
        groups: [{ id: 'g1', name: 'Mine', shas: mine.map((m) => m.sha1) }],
        from_pack: pack.map((m) => m.sha1),
        needed: [],
      }),
    );
    await open();
    await sectionsShown();
    await fireEvent.click(screen.getByTestId('pg-next'));
    expect(shown()[0]).toBe('[Mine: 30]');
    const title = header('group:g1').getByRole('button', { name: 'Mine' });
    title.focus();
    await fireEvent.click(title);
    // The second page still exists, so staying on it would hide what was just closed.
    await waitFor(() =>
      expect(shown().slice(0, 3)).toEqual(['[Mine: 30]', '[From the pack: 30]', 'P00']),
    );
    expect(screen.getByTestId('pg-next')).toBeTruthy();
    expect(document.activeElement?.textContent?.trim()).toBe('Mine');
  });

  it('selects a section into the bulk bar and puts the selection into a new group', async () => {
    api.modsGroupsExist.mockResolvedValue(ok(true));
    await open();
    await sectionsShown();
    await fireEvent.click(
      header('pack').getByRole('checkbox', { name: 'Select all in From the pack' }),
    );
    expect(screen.getByText(/3 selected/i)).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Group…' }));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText('Group for 3 mods')).toBeTruthy();
    await fireEvent.input(within(dialog).getByRole('textbox'), { target: { value: 'Build' } });

    api.modsGroupAssign.mockResolvedValueOnce({
      status: 'error',
      error: { kind: 'mod_group_name_invalid', name: 'Build', reason: 'taken' },
    });
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(within(dialog).getByRole('alert').textContent).toMatch(/Build/));
    expect(shown()).toContain('[From the pack: 3 · 1 disabled]');

    api.modsGroupAssign.mockResolvedValueOnce(ok(withGroups(['g', 'Build', ['A', 'B', 'C']])));
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(api.modsGroupAssign).toHaveBeenLastCalledWith('i', ['A', 'B', 'C'], {
      kind: 'new',
      name: 'Build',
    });
    expect(shown()[0]).toBe('[Build: 3 · 1 disabled]');
    expect(screen.queryByText(/3 selected/i)).toBeNull();
  });

  it('opens on the group a mod is in, and takes it out', async () => {
    api.modsGroupsExist.mockResolvedValue(ok(true));
    api.modsGroupsView.mockResolvedValue(ok(withGroups(['g', 'Build', ['Own']])));
    await open();
    await sectionsShown();
    await rowMenu('Own');
    await fireEvent.click(screen.getByText('Group…'));
    const dialog = within(screen.getByRole('dialog'));
    expect((dialog.getByRole('radio', { name: 'Build' }) as HTMLInputElement).checked).toBe(true);
    await fireEvent.click(dialog.getByRole('radio', { name: 'No group' }));
    api.modsGroupAssign.mockResolvedValue(ok(withGroups(['g', 'Build', []])));
    await fireEvent.click(dialog.getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(shown()[0]).toBe('[Build: 0]'));
    expect(api.modsGroupAssign).toHaveBeenCalledWith('i', ['Own'], { kind: 'none' });
  });

  it('switches the whole group through the guarded path, whatever a filter shows of it', async () => {
    api.modsGroupsExist.mockResolvedValue(ok(true));
    api.modsGroupsView.mockResolvedValue(ok(withGroups(['g', 'Build', ['A', 'C', 'B']])));
    await open();
    await sectionsShown();
    await fireEvent.click(header('group:g').getByRole('button', { name: 'Enable group (1)' }));
    expect(ops.enableMods.mock.calls[0][1]).toEqual([{ sha1: 'B', name: 'B' }]);
    expect(ops.enableMods.mock.calls[0][2]).toEqual({ bulk: true });
    await waitFor(() => expect(api.modsListInstalled).toHaveBeenCalledTimes(2));

    api.modsListInstalled.mockResolvedValue(ok([mk('A'), mk('B'), mk('C'), mk('Lib'), mk('Own')]));
    await fireEvent.input(screen.getByRole('searchbox'), { target: { value: 'c' } });
    await waitFor(() => expect(shown()).toEqual(['[Build: 1 of 3 · 1 disabled]', 'C']));
    await fireEvent.click(header('group:g').getByRole('button', { name: 'Enable group (1)' }));
    const off = await waitFor(() =>
      header('group:g').getByRole('button', { name: 'Disable group (3)' }),
    );
    await waitFor(() => expect((off as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(off);
    expect(ops.disableMods.mock.calls[0][1].map((x: { sha1: string }) => x.sha1)).toEqual([
      'A',
      'B',
      'C',
    ]);
  });

  it('switches a mod that was updated a moment ago, as its header counts it', async () => {
    api.modsGroupsExist.mockResolvedValue(ok(true));
    api.modsGroupsView.mockResolvedValueOnce(ok(withGroups(['g', 'Build', ['A', 'C']])));
    await open();
    await sectionsShown();
    // C got a new jar; the backend has not said where it belongs yet.
    api.modsGroupsView.mockReturnValue(new Promise(() => {}));
    api.modsListInstalled.mockResolvedValue(
      ok([mk('A'), mk('B'), mk('C', { sha1: 'C2', project_id: 'p-C' }), mk('Lib'), mk('Own')]),
    );
    for (const cb of listeners.modInstalled) cb({ payload: { instance_id: 'i' } });
    await waitFor(() => expect(shown()).toContain('[From the pack: 1]'));
    await fireEvent.click(header('group:g').getByRole('button', { name: 'Disable group (2)' }));
    expect(ops.disableMods.mock.calls[0][1].map((x: { sha1: string }) => x.sha1)).toEqual([
      'A',
      'C2',
    ]);
  });

  it('never reads a group that left the list as «no group»', async () => {
    api.modsGroupsExist.mockResolvedValue(ok(true));
    api.modsGroupsView.mockResolvedValueOnce(ok(withGroups(['g', 'Build', ['Own']])));
    await open();
    await sectionsShown();
    await rowMenu('Own');
    await fireEvent.click(screen.getByText('Group…'));
    // A re-read fails while the dialog is open: its groups are gone from the list.
    api.modsGroupsView.mockResolvedValueOnce({
      status: 'error',
      error: { kind: 'mod_groups_unusable', path: 'P', details: 'busy' },
    });
    for (const cb of listeners.modsReconciled) cb({ payload: { instance_id: 'i' } });
    await screen.findByTestId('mod-groups-error');
    api.modsGroupAssign.mockResolvedValue({
      status: 'error',
      error: { kind: 'mod_group_not_found' },
    });
    const dialog = within(screen.getByRole('dialog'));
    await fireEvent.click(dialog.getByRole('button', { name: 'Done' }));
    expect(api.modsGroupAssign).toHaveBeenCalledWith('i', ['Own'], { kind: 'existing', id: 'g' });
    expect((await dialog.findByRole('alert')).textContent).toMatch(/no longer exists/);
  });

  it('moves and deletes a group from its menu, one question before the delete', async () => {
    api.modsGroupsExist.mockResolvedValue(ok(true));
    const two = withGroups(['g', 'Build', ['A']], ['h', 'Video', ['C']]);
    api.modsGroupsView.mockResolvedValue(ok(two));
    await open();
    await sectionsShown();
    const menu = async (key: string, item: string) => {
      await fireEvent.click(header(key).getByRole('button', { name: /Actions for the group/ }));
      await fireEvent.click(screen.getByText(item));
    };
    api.modsGroupMove.mockResolvedValue(
      ok(withGroups(['h', 'Video', ['C']], ['g', 'Build', ['A']])),
    );
    await menu('group:h', 'Move up');
    await waitFor(() => expect(shown()[0]).toBe('[Video: 1]'));
    expect(api.modsGroupMove).toHaveBeenCalledWith('i', 'h', 'up');

    await menu('group:h', 'Delete group…');
    expect(api.modsGroupDelete).not.toHaveBeenCalled();
    await waitFor(() => expect(document.activeElement?.textContent?.trim()).toBe('Cancel'));
    api.modsGroupDelete.mockResolvedValue(ok(withGroups(['g', 'Build', ['A']])));
    await fireEvent.click(screen.getByRole('button', { name: 'Delete group' }));
    await waitFor(() => expect(shown()[0]).toBe('[Build: 1]'));
    expect(shown()).toContain('C');
    await waitFor(() => expect(document.activeElement?.textContent?.trim()).toBe('Build'));
  });

  it('says the groups could not be read, keeps the plain list and tries again', async () => {
    api.modsGroupsExist.mockResolvedValue({
      status: 'error',
      error: { kind: 'mod_groups_unusable', path: 'P', details: 'bad json' },
    });
    api.modsGroupsView.mockResolvedValueOnce({
      status: 'error',
      error: { kind: 'mod_groups_unusable', path: 'P', details: 'bad json' },
    });
    await open();
    const notice = await screen.findByTestId('mod-groups-error');
    expect(notice.textContent).toMatch(/shown without them.*P.*bad json/s);
    expect(shown()).toEqual(['A', 'B', 'C', 'Lib', 'Own']);
    const again = within(notice).getByRole('button', { name: 'Try again' });
    again.focus();
    await fireEvent.click(again);
    await sectionsShown();
    expect(screen.queryByTestId('mod-groups-error')).toBeNull();
    await waitFor(() =>
      expect(document.activeElement?.textContent?.trim()).toBe('Added to the pack'),
    );
  });
});
