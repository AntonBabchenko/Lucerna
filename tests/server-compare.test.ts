import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { locale } from '$lib/i18n';
import type { ModDifference } from '$lib/ipc/bindings';

const ipc = vi.hoisted(() => ({
  serverCompareMods: vi.fn(),
  executeRepair: vi.fn(),
  runningInstances: vi.fn(),
}));
vi.mock('$lib/ipc/bindings', () => ({ commands: ipc }));
vi.mock('$lib/toasts/toasts.svelte', () => ({ pushSuccess: vi.fn(), pushWarning: vi.fn() }));

import {
  __resetDeferredRepairsForTest,
  drainDeferredRepairs,
  isDeferred,
} from '$lib/logs/deferred-repairs.svelte';
import ServerCompare from '$lib/servers/compare/ServerCompare.svelte';

const difference: ModDifference = {
  missing: [
    { name: 'Backpack', version: '11', server_sha1: 'sa', switched_off: null, named: true },
  ],
  different: [
    { name: 'Lootr', old_sha1: 'pc', server_sha1: 'sc', have: '1', want: '2', named: false },
  ],
  extra: [
    {
      name: 'Jade',
      version: '15',
      sha1: 'pj',
      needed_by: ['Addon'],
      named: false,
      duplicate: false,
    },
  ],
  unread: [],
};
const none: ModDifference = { missing: [], different: [], extra: [], unread: [] };
const answer = (d: ModDifference) => ({
  status: 'ok',
  data: { server_name: 'Dacha', result: { kind: 'compared', difference: d } },
});
const show = (over: Record<string, unknown> = {}) => {
  const on = { onCancel: vi.fn(), onApplied: vi.fn(), onCompared: vi.fn() };
  render(ServerCompare, {
    props: { instanceId: 'inst', instanceName: 'I', serverId: 'srv', ...on, ...over },
  });
  return on;
};
const box = (key: string) => screen.getByTestId(`compare-row-${key}`) as HTMLInputElement;

describe('ServerCompare', () => {
  beforeAll(() => locale.set('en'));
  beforeEach(() => {
    vi.resetAllMocks();
    __resetDeferredRepairsForTest();
    ipc.runningInstances.mockResolvedValue([]);
  });

  it('applies exactly what is ticked, then compares again', async () => {
    ipc.serverCompareMods
      .mockResolvedValueOnce(answer(difference))
      .mockResolvedValueOnce(answer(none));
    ipc.executeRepair.mockResolvedValue({ status: 'ok', data: null });
    const on = show();
    const fix = await screen.findByTestId('compare-fix');
    expect(fix.textContent).toContain('(2)');
    expect(box('extra:pj').checked).toBe(false);
    await fireEvent.click(box('different:pc'));
    await fireEvent.click(box('extra:pj'));
    await fireEvent.click(fix);
    expect(await screen.findByTestId('compare-same')).toBeTruthy();
    expect(ipc.executeRepair).toHaveBeenCalledWith('inst', {
      kind: 'match_server',
      server_id: 'srv',
      change: { add: ['sa'], enable: [], replace: [], disable: ['pj'] },
    });
    expect(on.onApplied).toHaveBeenCalledTimes(1);
    expect(on.onCompared.mock.calls).toEqual([[true], [false]]);
  });

  it('compares again once the queued change is through', async () => {
    ipc.serverCompareMods
      .mockResolvedValueOnce(answer(difference))
      .mockResolvedValueOnce(answer(none));
    ipc.executeRepair.mockResolvedValue({ status: 'ok', data: null });
    // Any game holds repairs off, another profile's too.
    ipc.runningInstances.mockResolvedValueOnce([{ instance_id: 'other' }]);
    show();
    await fireEvent.click(await screen.findByTestId('compare-fix'));
    await screen.findByTestId('compare-queued');
    await drainDeferredRepairs();
    expect(await screen.findByTestId('compare-same')).toBeTruthy();
    expect(ipc.serverCompareMods).toHaveBeenCalledTimes(2);
  });

  it('queues the change while this profile is running', async () => {
    ipc.serverCompareMods.mockResolvedValue(answer(difference));
    ipc.runningInstances.mockResolvedValue([{ instance_id: 'inst' }]);
    const on = show();
    await fireEvent.click(await screen.findByTestId('compare-fix'));
    expect(await screen.findByTestId('compare-queued')).toBeTruthy();
    expect(isDeferred('inst', 'server:srv')).toBe(true);
    expect(ipc.executeRepair).not.toHaveBeenCalled();
    expect(on.onApplied).not.toHaveBeenCalled();
  });

  it('compares again after a refused change, without calling it applied', async () => {
    ipc.serverCompareMods.mockResolvedValue(answer(difference));
    ipc.executeRepair.mockResolvedValue({
      status: 'error',
      error: { kind: 'server_match_stale' },
    });
    const on = show();
    await fireEvent.click(await screen.findByTestId('compare-fix'));
    await waitFor(() => expect(ipc.serverCompareMods).toHaveBeenCalledTimes(2));
    expect(on.onApplied).not.toHaveBeenCalled();
  });

  it('says that the server has nothing more to ask when only own mods are left', async () => {
    const own = { ...none, extra: difference.extra };
    ipc.serverCompareMods.mockResolvedValueOnce(answer(own));
    show();
    expect(await screen.findByTestId('compare-only-extra')).toBeTruthy();
    expect(box('extra:pj').checked).toBe(false);
  });

  it('does not say so while a file could not be compared', async () => {
    const own = { ...none, extra: difference.extra, unread: ['x.jar'] };
    ipc.serverCompareMods.mockResolvedValueOnce(answer(own));
    show();
    await screen.findByTestId('compare-unread');
    expect(screen.queryByTestId('compare-only-extra')).toBeNull();
  });

  it('cannot apply nothing', async () => {
    ipc.serverCompareMods.mockResolvedValue(answer({ ...none, extra: difference.extra }));
    show();
    expect(((await screen.findByTestId('compare-fix')) as HTMLButtonElement).disabled).toBe(true);
  });

  it('says what does not fit instead of listing mods of another platform', async () => {
    ipc.serverCompareMods.mockResolvedValue({
      status: 'ok',
      data: {
        server_name: 'Dacha',
        result: {
          kind: 'other_platform',
          server_mc: '1.21.1',
          server_loader: 'neoforge',
          profile_mc: '1.20.1',
          profile_loader: 'forge',
        },
      },
    });
    show();
    const text = (await screen.findByTestId('compare-other-platform')).textContent ?? '';
    for (const part of ['1.21.1', 'NeoForge', '1.20.1', 'Forge']) expect(text).toContain(part);
    expect(screen.queryByTestId('compare-fix')).toBeNull();
  });

  it('names the files it could not compare even when the rest matches', async () => {
    ipc.serverCompareMods.mockResolvedValue(answer({ ...none, unread: ['broken.jar'] }));
    show();
    expect((await screen.findByTestId('compare-unread')).textContent).toContain('broken.jar');
  });

  it('offers to try again when the comparison failed', async () => {
    ipc.serverCompareMods.mockResolvedValueOnce({
      status: 'error',
      error: { kind: 'server_match_stale' },
    });
    ipc.serverCompareMods.mockResolvedValueOnce(answer(none));
    show();
    await screen.findByTestId('compare-failed');
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByTestId('compare-same')).toBeTruthy();
  });
});
