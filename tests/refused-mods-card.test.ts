import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { locale } from '$lib/i18n';
import type { RefusedMod, ResolveTier } from '$lib/ipc/bindings';

const ipc = vi.hoisted(() => ({
  resolveRefusedMods: vi.fn(),
  executeRepair: vi.fn(),
  modsVersions: vi.fn(),
  modsResolveInstallPlan: vi.fn(),
  modsProject: vi.fn(),
}));
const installModWithDeps = vi.hoisted(() => vi.fn());
const decideModInstall = vi.hoisted(() => vi.fn());
const toasts = vi.hoisted(() => ({ pushSuccess: vi.fn(), pushWarning: vi.fn() }));
vi.mock('$lib/ipc/bindings', () => ({ commands: ipc }));
vi.mock('$lib/mods/dep-prompt', () => ({ decideModInstall }));
vi.mock('$lib/tasks/adapters/mod-install', () => ({ installModWithDeps }));
vi.mock('$lib/toasts/toasts.svelte', () => toasts);

import { __resetDeferredRepairsForTest, isDeferred } from '$lib/logs/deferred-repairs.svelte';
import RefusedModsCard from '$lib/logs/RefusedModsCard.svelte';

const mod = (id: string, over: Partial<RefusedMod>): RefusedMod => ({
  id,
  title: null,
  name: id,
  installed_version: null,
  server_version: null,
  fix: { kind: 'install' },
  ...over,
});
const exact = (id: string, version: string, isServer = true) =>
  ({
    tier: 'exact',
    candidate: {
      target: { source: 'modrinth', project_id: id, version_id: `${id}-${version}` },
      display: { name: id },
      version_label: version,
      is_server_version: isServer,
    },
  }) as unknown as ResolveTier;
const lootr = mod('lootr', {
  installed_version: '1.1',
  server_version: '1.2',
  fix: {
    kind: 'other_version',
    sha1: 'aa',
    project: { source: 'modrinth', project_id: 'lootr' },
    or_absent: false,
    needed_by: [],
  },
});

const show = (mods: RefusedMod[], over: Record<string, unknown> = {}) =>
  render(RefusedModsCard, {
    props: {
      mods,
      instanceId: 'inst',
      mcVersion: '1.21.1',
      loader: 'neoforge' as const,
      onSearch: vi.fn(),
      ...over,
    },
  });
const resolved = (...data: ResolveTier[]) =>
  ipc.resolveRefusedMods.mockResolvedValue({ status: 'ok', data });

describe('RefusedModsCard', () => {
  beforeAll(() => locale.set('en'));
  beforeEach(() => {
    vi.resetAllMocks();
    __resetDeferredRepairsForTest();
  });

  it('asks about the mods that need it and keeps each answer with its own mod', async () => {
    resolved(exact('pack', '11.5'), exact('lootr', '1.2'));
    show([mod('pack', {}), mod('off', { fix: { kind: 'enable', sha1: 'ee' } }), lootr]);
    expect((await screen.findByTestId('refused-install-pack')).textContent).toContain('11.5');
    expect(screen.getByTestId('refused-swap-lootr').textContent).toContain('1.2');
    expect(screen.getByTestId('refused-enable-off')).toBeTruthy();
    expect(ipc.resolveRefusedMods.mock.calls[0][1].map((w: { id: string }) => w.id)).toEqual([
      'pack',
      'lootr',
    ]);
  });

  it('offers to ask again when the catalogues could not be asked', async () => {
    ipc.resolveRefusedMods.mockResolvedValueOnce({ status: 'error', error: { kind: 'x' } });
    show([mod('pack', {})]);
    const retry = await screen.findByTestId('refused-retry-pack');
    expect(screen.queryByTestId('refused-search-pack')).toBeNull();
    resolved(exact('pack', '11.5'));
    await fireEvent.click(retry);
    expect(await screen.findByTestId('refused-install-pack')).toBeTruthy();
  });

  it('puts the new version in the place of the old one and then says to join again', async () => {
    resolved(exact('lootr', '1.2'));
    ipc.executeRepair.mockResolvedValue({ status: 'ok', data: null });
    show([lootr]);
    await fireEvent.click(await screen.findByTestId('refused-swap-lootr'));
    expect(ipc.executeRepair).toHaveBeenCalledWith('inst', {
      kind: 'swap_version',
      old_sha1: 'aa',
      target: { source: 'modrinth', project_id: 'lootr', version_id: 'lootr-1.2' },
    });
    expect(await screen.findByTestId('refused-rejoin')).toBeTruthy();
  });

  it('a mod refused again is not done because it was dealt with before', async () => {
    const jade = mod('jade', { fix: { kind: 'disable', sha1: 'jj', needed_by: [] } });
    ipc.executeRepair.mockResolvedValue({ status: 'ok', data: null });
    const { unmount } = show([jade]);
    await fireEvent.click(await screen.findByTestId('refused-disable-jade'));
    await screen.findByTestId('refused-rejoin');
    unmount();
    show([jade]);
    expect(await screen.findByTestId('refused-disable-jade')).toBeTruthy();
    expect(screen.queryByTestId('refused-rejoin')).toBeNull();
  });

  it('asks about the dependencies of one mod after another', async () => {
    resolved(exact('pack', '11.5'), exact('lib', '2'));
    ipc.modsVersions.mockImplementation((_s: string, id: string) =>
      Promise.resolve({
        status: 'ok',
        data: [
          { source: 'modrinth', project_id: id, version_id: id === 'lib' ? 'lib-2' : 'pack-11.5' },
        ],
      }),
    );
    ipc.modsResolveInstallPlan.mockResolvedValue({ status: 'ok', data: {} });
    decideModInstall.mockImplementation((_p: unknown, primary: { project_id: string }) =>
      Promise.resolve({
        kind: 'prompt',
        prompt: {
          primary,
          primaryProjectName: primary.project_id,
          required: [],
          optional: [],
          incompatible: [],
          unresolvable: [],
          loaderRequirements: [],
        },
      }),
    );
    installModWithDeps.mockResolvedValue({ status: 'ok', data: {} });
    show([mod('pack', {}), mod('lib', {})]);
    await fireEvent.click(await screen.findByTestId('refused-install-pack'));
    await fireEvent.click(screen.getByTestId('refused-install-lib'));
    for (const id of ['pack', 'lib']) {
      const dialog = await screen.findByRole('dialog');
      await waitFor(() => expect(dialog.textContent).toContain(id));
      await fireEvent.click(dialog.querySelector('.btn-primary') as HTMLElement);
      await waitFor(() => expect(installModWithDeps.mock.calls.at(-1)?.[1]).toBe(id));
    }
    expect(installModWithDeps).toHaveBeenCalledTimes(2);
  });

  it('waits for the game to close, and does not call that done', async () => {
    resolved(exact('lootr', '1.2'));
    show([lootr], { gameRunning: true });
    await fireEvent.click(await screen.findByTestId('refused-swap-lootr'));
    await waitFor(() => expect(isDeferred('inst', 'aa')).toBe(true));
    expect(ipc.executeRepair).not.toHaveBeenCalled();
    expect(screen.queryByTestId('refused-swap-lootr')).toBeNull();
    expect(screen.queryByTestId('refused-rejoin')).toBeNull();
  });

  it('never installs another version than the button named', async () => {
    resolved(exact('pack', '11.5'));
    ipc.modsVersions.mockResolvedValue({ status: 'ok', data: [{ version_id: 'pack-12' }] });
    show([mod('pack', {})]);
    await fireEvent.click(await screen.findByTestId('refused-install-pack'));
    await waitFor(() => expect(toasts.pushWarning).toHaveBeenCalled());
    expect(installModWithDeps).not.toHaveBeenCalled();
  });

  it('installs through the plan of the mod browser', async () => {
    resolved(exact('pack', '11.5'));
    ipc.modsVersions.mockResolvedValue({ status: 'ok', data: [{ version_id: 'pack-11.5' }] });
    ipc.modsResolveInstallPlan.mockResolvedValue({ status: 'ok', data: {} });
    decideModInstall.mockResolvedValue({ kind: 'install', primaryProjectName: 'Pack' });
    installModWithDeps.mockResolvedValue({ status: 'ok', data: null });
    show([mod('pack', {})]);
    await fireEvent.click(await screen.findByTestId('refused-install-pack'));
    expect(await screen.findByTestId('refused-rejoin')).toBeTruthy();
    expect(installModWithDeps.mock.calls[0].slice(0, 2)).toEqual(['inst', 'Pack']);
  });

  it('lets the user pick the version when the server did not name one', async () => {
    resolved(exact('lootr', '1.3', false));
    ipc.modsVersions.mockResolvedValue({
      status: 'ok',
      data: [{ version_id: 'v2', version_number: '1.2' }],
    });
    show([{ ...lootr, server_version: null }]);
    await fireEvent.click(await screen.findByTestId('refused-pick-lootr'));
    expect(await screen.findByTestId('refused-version-lootr')).toBeTruthy();
    expect(screen.queryByTestId('refused-put-lootr')).toBeNull();
  });

  it('sends the user for the version only to a screen that shows it', async () => {
    resolved(exact('lootr', '1.3', false));
    ipc.modsVersions.mockResolvedValue({
      status: 'ok',
      data: [{ version_id: 'v1', version_number: '1.1' }],
    });
    const unsaid = { ...lootr, server_version: null };
    const forge = show([unsaid], { loader: 'forge' });
    await fireEvent.click(await screen.findByTestId('refused-pick-lootr'));
    expect(await screen.findByText(/disconnect screen/)).toBeTruthy();
    forge.unmount();
    // NeoForge shows the number of its protocol there, not the mod's version.
    show([unsaid]);
    await fireEvent.click(await screen.findByTestId('refused-pick-lootr'));
    expect(await screen.findByText(/NeoForge doesn't say/)).toBeTruthy();
    expect(screen.queryByText(/disconnect screen/)).toBeNull();
  });

  it('sends a mod nobody has to the search, by the name the game printed', async () => {
    resolved({ tier: 'unresolved' });
    const onSearch = vi.fn();
    show([mod('steeds', { title: 'Superb Steeds' })], { onSearch });
    await fireEvent.click(await screen.findByTestId('refused-search-steeds'));
    expect(onSearch).toHaveBeenCalledWith('Superb Steeds');
  });

  it('warns that other mods need the one the server lacks', () => {
    show([mod('lib', { fix: { kind: 'disable', sha1: 'dd', needed_by: ['Jade'] } })]);
    expect(screen.getByTestId('refused-row-lib').textContent).toContain('Jade');
  });

  it('says so when nothing is left', () => {
    show([]);
    expect(screen.getByTestId('refused-none')).toBeTruthy();
  });
});
