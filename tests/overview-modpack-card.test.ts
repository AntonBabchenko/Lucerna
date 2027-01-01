import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    modpacksCheckUpdates: vi.fn(),
    modpackFetchToTemp: vi.fn(),
    modpackComputeUpdate: vi.fn(),
    modpackApplyUpdate: vi.fn(),
    listWorldNames: vi.fn(async () => ({ status: 'ok', data: [] })),
  },
}));
vi.mock('$lib/ipc/format-error', () => ({
  formatError: vi.fn((e: { kind: string }) => `formatted:${e.kind}`),
}));
vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: ((m: unknown) => void) | null = null;
  },
}));

import type { ModpackInstanceUpdate } from '$lib/ipc/bindings';
import { commands } from '$lib/ipc/bindings';
import { modpackUpdates } from '$lib/modpacks/modpack-updates.svelte';
import ModpackCard from '$lib/overview/ModpackCard.svelte';

const modrinthInst = {
  id: 'i1',
  name: 'ATM9',
  mc_version: '1.20.1',
  loader: 'forge' as const,
  loader_version: '47.2.0',
  max_heap_mb: 4096,
  min_heap_mb: null,
  extra_jvm_args: '',
  created_unix_ms: null,
  ready: true,
  has_icon: false,
  mrpack_name: 'All the Mods 9',
  mrpack_version: '0.2.60',
  mrpack_project_id: 'p1',
  mrpack_source: 'modrinth' as const,
  mrpack_summary: 'Kitchen-sink pack',
  mrpack_version_id: 'v60',
  integrity: null,
  imported_from: null,
  created_from_server: null,
  from_friend: false,
  java: null,
};

function okData(data: ModpackInstanceUpdate[]) {
  return { status: 'ok' as const, data };
}

const V64 = {
  id: 'v64',
  name: 'ATM9 0.2.64',
  version_number: '0.2.64',
  game_versions: ['1.20.1'],
  loaders: ['forge'],
  date_published: '',
};

const DIFF = {
  added: [],
  removed: [],
  updated: [],
  new_version_number: '0.2.64',
  version_bump: null,
};

it('a set from a friend is called that, and no catalogue is asked about it', () => {
  const { getByTestId, queryByTestId } = render(ModpackCard, {
    props: {
      instance: {
        ...modrinthInst,
        mrpack_source: null,
        mrpack_project_id: null,
        from_friend: true,
      },
      onOpenPack: () => {},
    },
  });
  expect(getByTestId('overview-modpack-card').textContent).toContain('From a friend');
  expect(queryByTestId('modpack-check-update')).toBeNull();
});

/** The shared store says 0.2.64 is out, so the card offers its Update button. */
async function sweepUpdateAvailable() {
  vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
    okData([{ instance_id: 'i1', status: { kind: 'update_available', entry: V64 } }]),
  );
  await modpackUpdates.sweep(['i1'], { force: true });
}

/** A command answer the test releases by hand. */
function deferred<T>() {
  let resolve: (v: T) => void = () => {};
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

afterEach(() => {
  vi.clearAllMocks();
  modpackUpdates.reset();
});

describe('ModpackCard', () => {
  // Plan §5b V2 (carried from V1): a pack whose version already carries its «v» read «vv2.1.0».
  // A «v» goes only before a version that starts with a digit (displayVersion).
  it('never doubles the «v» of a version that has its own', async () => {
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([
        {
          instance_id: 'i1',
          status: {
            kind: 'update_available',
            entry: {
              id: 'v64',
              name: 'ATM9 v0.2.64',
              version_number: 'v0.2.64',
              game_versions: ['1.20.1'],
              loaders: ['forge'],
              date_published: '',
            },
          },
        },
      ]),
    );
    await modpackUpdates.sweep(['i1'], { force: true });
    const { container, getByTestId } = render(ModpackCard, {
      props: { instance: { ...modrinthInst, mrpack_version: 'v0.2.60' }, onOpenPack: () => {} },
    });
    expect(container.textContent).toContain('v0.2.60');
    expect(getByTestId('modpack-update-available').textContent?.trim()).toBe('Update: v0.2.64');
    expect(container.textContent).not.toContain('vv');
  });

  it('renders pack name, version and source', () => {
    const { getByText } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {} },
    });
    expect(getByText(/All the Mods 9/)).toBeTruthy();
    expect(getByText(/0\.2\.60/)).toBeTruthy();
    expect(getByText('Modrinth')).toBeTruthy();
  });

  it('reflects an available update from the store without a manual click', async () => {
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([
        {
          instance_id: 'i1',
          status: {
            kind: 'update_available',
            entry: {
              id: 'v64',
              name: 'ATM9 0.2.64',
              version_number: '0.2.64',
              game_versions: ['1.20.1'],
              loaders: ['forge'],
              date_published: '',
            },
          },
        },
      ]),
    );
    await modpackUpdates.sweep(['i1'], { force: true });
    const { getByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {} },
    });
    expect(getByTestId('modpack-update-available').textContent).toContain('0.2.64');
  });

  it('shows an update chip after clicking check', async () => {
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([
        {
          instance_id: 'i1',
          status: {
            kind: 'update_available',
            entry: {
              id: 'v64',
              name: 'ATM9 0.2.64',
              version_number: '0.2.64',
              game_versions: ['1.20.1'],
              loaders: ['forge'],
              date_published: '',
            },
          },
        },
      ]),
    );
    const { getByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-check-update'));
    await waitFor(() =>
      expect(getByTestId('modpack-update-available').textContent).toContain('0.2.64'),
    );
  });

  it('shows up-to-date when no newer version exists', async () => {
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([{ instance_id: 'i1', status: { kind: 'up_to_date' } }]),
    );
    const { getByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-check-update'));
    await waitFor(() => expect(getByTestId('modpack-up-to-date')).toBeTruthy());
  });

  it('shows an inline error when the check fails', async () => {
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([{ instance_id: 'i1', status: { kind: 'check_failed', message: 'offline' } }]),
    );
    const { getByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-check-update'));
    await waitFor(() => expect(getByTestId('modpack-update-error')).toBeTruthy());
  });

  it('shows a not-checkable note for a CF pack without an API key', async () => {
    const cf = { ...modrinthInst, mrpack_source: 'curseforge' as const };
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([
        { instance_id: 'i1', status: { kind: 'not_checkable', reason: 'needs_curseforge_key' } },
      ]),
    );
    const { getByTestId, queryByTestId } = render(ModpackCard, {
      props: { instance: cf, onOpenPack: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-check-update'));
    await waitFor(() => expect(getByTestId('modpack-not-checkable')).toBeTruthy());
    // The check button is available for all sources now (no Modrinth-only gate).
    expect(queryByTestId('modpack-check-update')).not.toBeNull();
  });

  it('shows an Update button when an update is available and starts the flow on click', async () => {
    vi.mocked(commands.modpackFetchToTemp).mockResolvedValue({
      status: 'ok',
      data: '/tmp/p.mrpack',
    });
    vi.mocked(commands.modpackComputeUpdate).mockResolvedValue({
      status: 'ok',
      data: {
        added: [],
        removed: [],
        updated: [],
        new_version_number: '0.2.64',
        version_bump: null,
      },
    });
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([
        {
          instance_id: 'i1',
          status: {
            kind: 'update_available',
            entry: {
              id: 'v64',
              name: 'ATM9 0.2.64',
              version_number: '0.2.64',
              game_versions: ['1.20.1'],
              loaders: ['forge'],
              date_published: '',
            },
          },
        },
      ]),
    );
    await modpackUpdates.sweep(['i1'], { force: true });
    const { getByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {}, onUpdated: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-update-apply'));
    await waitFor(() =>
      expect(commands.modpackFetchToTemp).toHaveBeenCalledWith('modrinth', 'p1', 'v64'),
    );
  });

  it('does not show an Update button when up to date', async () => {
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([{ instance_id: 'i1', status: { kind: 'up_to_date' } }]),
    );
    await modpackUpdates.sweep(['i1'], { force: true });
    const { queryByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {}, onUpdated: () => {} },
    });
    expect(queryByTestId('modpack-update-apply')).toBeNull();
  });

  it('applies on confirm: invalidate + forced re-sweep + onUpdated, badge flips to up-to-date', async () => {
    vi.mocked(commands.modpackFetchToTemp).mockResolvedValue({
      status: 'ok',
      data: '/tmp/p.mrpack',
    });
    vi.mocked(commands.modpackComputeUpdate).mockResolvedValue({
      status: 'ok',
      data: {
        added: [],
        removed: [],
        updated: [],
        new_version_number: '0.2.64',
        version_bump: null,
      },
    });
    vi.mocked(commands.modpackApplyUpdate).mockResolvedValue({
      status: 'ok',
      data: { instance: modrinthInst, inert_loader_jars: [], details: [] },
    });
    // First sweep → update available; the post-confirm forced re-sweep → up to date.
    vi.mocked(commands.modpacksCheckUpdates)
      .mockResolvedValueOnce(
        okData([
          {
            instance_id: 'i1',
            status: {
              kind: 'update_available',
              entry: {
                id: 'v64',
                name: 'ATM9 0.2.64',
                version_number: '0.2.64',
                game_versions: ['1.20.1'],
                loaders: ['forge'],
                date_published: '',
              },
            },
          },
        ]),
      )
      .mockResolvedValue(okData([{ instance_id: 'i1', status: { kind: 'up_to_date' } }]));
    await modpackUpdates.sweep(['i1'], { force: true });
    const onUpdated = vi.fn();
    const { getByTestId, findByTestId, queryByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {}, onUpdated },
    });
    await fireEvent.click(getByTestId('modpack-update-apply'));
    // The diff-confirm dialog mounts off updateFlow.diff.
    const confirmBtn = await findByTestId('update-confirm');
    await fireEvent.click(confirmBtn);
    await waitFor(() => expect(onUpdated).toHaveBeenCalled());
    expect(commands.modpackApplyUpdate).toHaveBeenCalled();
    // The forced re-sweep flips the card to up-to-date and removes the Update button.
    await waitFor(() => expect(getByTestId('modpack-up-to-date')).toBeTruthy());
    expect(queryByTestId('modpack-update-apply')).toBeNull();
  });

  it('surfaces an apply error inline', async () => {
    vi.mocked(commands.modpackFetchToTemp).mockResolvedValue({
      status: 'ok',
      data: '/tmp/p.mrpack',
    });
    vi.mocked(commands.modpackComputeUpdate).mockResolvedValue({
      status: 'ok',
      data: {
        added: [],
        removed: [],
        updated: [],
        new_version_number: '0.2.64',
        version_bump: null,
      },
    });
    vi.mocked(commands.modpackApplyUpdate).mockResolvedValue({
      status: 'error',
      error: { kind: 'io', path: '', details: 'io' },
    });
    vi.mocked(commands.modpacksCheckUpdates).mockResolvedValue(
      okData([
        {
          instance_id: 'i1',
          status: {
            kind: 'update_available',
            entry: {
              id: 'v64',
              name: 'ATM9 0.2.64',
              version_number: '0.2.64',
              game_versions: ['1.20.1'],
              loaders: ['forge'],
              date_published: '',
            },
          },
        },
      ]),
    );
    await modpackUpdates.sweep(['i1'], { force: true });
    const { getByTestId, findByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {}, onUpdated: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-update-apply'));
    const confirmBtn = await findByTestId('update-confirm');
    await fireEvent.click(confirmBtn);
    const err = await findByTestId('modpack-update-apply-error');
    expect(err.textContent).toContain('formatted:io');
  });

  // Nothing runs while the confirm dialog waits for a yes. The card used to
  // show its updating block from the first click on, so under the open dialog
  // it said an update was running.
  it('does not claim an update is running while its confirm dialog waits', async () => {
    vi.mocked(commands.modpackFetchToTemp).mockResolvedValue({
      status: 'ok',
      data: '/tmp/p.mrpack',
    });
    vi.mocked(commands.modpackComputeUpdate).mockResolvedValue({ status: 'ok', data: DIFF });
    await sweepUpdateAvailable();
    const { getByTestId, findByTestId, queryByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-update-apply'));
    await findByTestId('update-confirm');
    expect(queryByTestId('overview-modpack-updating')).toBeNull();
  });

  it('shows the update as running while the pack is fetched and while it applies', async () => {
    const fetched = deferred<Awaited<ReturnType<typeof commands.modpackFetchToTemp>>>();
    const applied = deferred<Awaited<ReturnType<typeof commands.modpackApplyUpdate>>>();
    vi.mocked(commands.modpackFetchToTemp).mockReturnValueOnce(fetched.promise);
    vi.mocked(commands.modpackComputeUpdate).mockResolvedValue({ status: 'ok', data: DIFF });
    vi.mocked(commands.modpackApplyUpdate).mockReturnValueOnce(applied.promise);
    await sweepUpdateAvailable();
    const { getByTestId, findByTestId, queryByTestId } = render(ModpackCard, {
      props: { instance: modrinthInst, onOpenPack: () => {} },
    });
    await fireEvent.click(getByTestId('modpack-update-apply'));
    const whileFetching = queryByTestId('overview-modpack-updating') !== null;
    fetched.resolve({ status: 'ok', data: '/tmp/p.mrpack' });
    await fireEvent.click(await findByTestId('update-confirm'));
    const whileApplying = queryByTestId('overview-modpack-updating') !== null;
    // Released before anything is asserted, so a failure here never leaves the
    // serial task lane blocked.
    applied.resolve({
      status: 'ok',
      data: { instance: modrinthInst, inert_loader_jars: [], details: [] },
    });
    await waitFor(() => expect(queryByTestId('overview-modpack-updating')).toBeNull());
    expect({ whileFetching, whileApplying }).toEqual({ whileFetching: true, whileApplying: true });
  });
});
