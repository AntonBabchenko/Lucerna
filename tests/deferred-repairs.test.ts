import { beforeEach, describe, expect, it, vi } from 'vitest';

const executeRepair = vi.fn();
const runningInstances = vi.fn();
const pushSuccess = vi.fn();
const pushWarning = vi.fn();

vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    executeRepair: (...a: unknown[]) => executeRepair(...a),
    runningInstances: () => runningInstances(),
  },
}));
vi.mock('$lib/ipc/format-error', () => ({ formatError: (e: unknown) => `fmt:${String(e)}` }));
vi.mock('$lib/toasts/toasts.svelte', () => ({
  pushSuccess: (...a: unknown[]) => pushSuccess(...a),
  pushWarning: (...a: unknown[]) => pushWarning(...a),
}));
// get(t) must yield an identity translate fn so toast calls don't throw.
vi.mock('$lib/i18n', () => ({
  t: {
    subscribe: (run: (v: (k: string, p?: unknown) => string) => void) => {
      run((k) => k);
      return () => {};
    },
  },
}));

import {
  __resetDeferredRepairsForTest,
  deferOrRunRepair,
  drainDeferredRepairs,
  forgetCompleted,
  isCompleted,
  isDeferred,
} from '$lib/logs/deferred-repairs.svelte';

beforeEach(() => {
  vi.resetAllMocks();
  __resetDeferredRepairsForTest();
  runningInstances.mockResolvedValue([]);
});

const choice = { kind: 'disable_mod', sha1: 'a' } as const;

describe('deferred-repairs', () => {
  it('runs immediately when not running', async () => {
    executeRepair.mockResolvedValue({ status: 'ok', data: null });
    const r = await deferOrRunRepair(false, {
      instanceId: 'i-run',
      sha1: 'a',
      label: 'Mod A',
      choice,
    });
    expect(r).toEqual({ deferred: false, ok: true });
    expect(executeRepair).toHaveBeenCalledWith('i-run', choice);
    expect(isCompleted('i-run', 'a')).toBe(true);
    expect(pushSuccess).toHaveBeenCalled();
  });

  it('defers (no executeRepair) when running, then drain applies it', async () => {
    executeRepair.mockResolvedValue({ status: 'ok', data: null });
    const r = await deferOrRunRepair(true, {
      instanceId: 'i-def',
      sha1: 'b',
      label: 'Mod B',
      choice,
    });
    expect(r).toEqual({ deferred: true, ok: true });
    expect(executeRepair).not.toHaveBeenCalled();
    expect(isDeferred('i-def', 'b')).toBe(true);
    expect(pushSuccess).toHaveBeenCalledTimes(1); // queued toast

    // A game closed while another one runs: the repair would be refused and lost.
    runningInstances.mockResolvedValue([{ instance_id: 'i-other' }]);
    expect(await drainDeferredRepairs()).toEqual([]);
    expect(executeRepair).not.toHaveBeenCalled();
    expect(isDeferred('i-def', 'b')).toBe(true);

    runningInstances.mockResolvedValue([]);
    expect(await drainDeferredRepairs()).toEqual(['i-def']);
    expect(executeRepair).toHaveBeenCalledWith('i-def', choice);
    expect(isDeferred('i-def', 'b')).toBe(false);
    expect(isCompleted('i-def', 'b')).toBe(true);
  });

  it('keeps a repair queued until it is through, and runs it once', async () => {
    let finish = (_: unknown) => {};
    executeRepair.mockReturnValue(new Promise((r) => (finish = r)));
    await deferOrRunRepair(true, { instanceId: 'i-once', sha1: 'd', label: 'Mod D', choice });
    const first = drainDeferredRepairs();
    await vi.waitFor(() => expect(executeRepair).toHaveBeenCalledTimes(1));
    expect(isDeferred('i-once', 'd')).toBe(true);
    // Two games closed one right after the other.
    expect(await drainDeferredRepairs()).toEqual([]);
    finish({ status: 'ok', data: null });
    expect(await first).toEqual(['i-once']);
    expect(executeRepair).toHaveBeenCalledTimes(1);
    expect(isDeferred('i-once', 'd')).toBe(false);
  });

  it('forgets that a mod was dealt with when asked', async () => {
    executeRepair.mockResolvedValue({ status: 'ok', data: null });
    await deferOrRunRepair(false, { instanceId: 'i-f', sha1: 'a', label: 'A', choice });
    forgetCompleted('i-f', 'other');
    expect(isCompleted('i-f', 'a')).toBe(true);
    forgetCompleted('i-f', 'a');
    expect(isCompleted('i-f', 'a')).toBe(false);
  });

  it('reports failure via warning toast on immediate run', async () => {
    executeRepair.mockResolvedValue({ status: 'error', error: 'boom' });
    const r = await deferOrRunRepair(false, {
      instanceId: 'i-err',
      sha1: 'c',
      label: 'Mod C',
      choice,
    });
    expect(r.ok).toBe(false);
    expect(pushWarning).toHaveBeenCalled();
    expect(isCompleted('i-err', 'c')).toBe(false);
  });
});
