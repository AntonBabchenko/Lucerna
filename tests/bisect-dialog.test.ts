import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { BisectPhase, BisectState, BisectView, LaunchView } from '$lib/ipc/bindings';

const c = vi.hoisted(() => ({
  bisectState: vi.fn(),
  bisectPreview: vi.fn(),
  bisectBegin: vi.fn(),
  bisectLaunch: vi.fn(),
  bisectAnswer: vi.fn(),
  bisectUndo: vi.fn(),
  bisectAskPartner: vi.fn(),
  bisectFinish: vi.fn(),
  stopInstance: vi.fn(),
  listWorlds: vi.fn(),
  modsListInstalled: vi.fn(),
}));
const disableMods = vi.hoisted(() => vi.fn());
const pushWarning = vi.hoisted(() => vi.fn());
const listeners = vi.hoisted(
  () => new Map<string, ((e: { payload: Record<string, unknown> }) => void)[]>(),
);
vi.mock('$lib/ipc/bindings', () => ({
  commands: c,
  events: new Proxy(
    {},
    {
      get: (_t, name: string) => ({
        listen: (cb: (e: { payload: Record<string, unknown> }) => void) => {
          listeners.set(name, [...(listeners.get(name) ?? []), cb]);
          return Promise.resolve(() => {});
        },
      }),
    },
  ),
}));
vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: ((m: unknown) => void) | null = null;
  },
}));
vi.mock('$lib/mods/mod-ops.svelte', () => ({ disableMods }));
vi.mock('$lib/toasts/toasts.svelte', () => ({ pushWarning }));

import BisectHost from '$lib/bisect/BisectHost.svelte';
import {
  __resetBisectForTests,
  bisectDialog,
  bisectState,
  openBisect,
} from '$lib/bisect/bisect.svelte';
import { modBrowserNav } from '$lib/settings/state.svelte';

const ok = <T>(data: T) => ({ status: 'ok', data }) as const;
const err = (error: unknown) => ({ status: 'error', error }) as const;

const launch: LaunchView = { number: 3, step: 'halve', left: 4, on: 12, suspicion: 12 };
const ready: BisectPhase = { kind: 'ready', launch, interrupted: false };
const question: BisectPhase = {
  kind: 'question',
  launch,
  question: 'different_crash',
  crash: 'NoClassDefFoundError: a/B',
};
function search(phase: BisectPhase, over: Partial<BisectView> = {}): BisectState {
  return {
    kind: 'search',
    search: {
      symptom: 'crash',
      world: null,
      mods: 48,
      always_on: 0,
      skipped: 0,
      answers: [
        { step: 'all', on: 48, said: 'problem', auto: true, crash: 'NPE' },
        { step: 'none', on: 0, said: 'no_problem', auto: false, crash: null },
      ],
      can_undo: true,
      phase,
      ...over,
    },
  };
}
const A = { sha1: 'sha-a', filename: 'a.jar', name: 'Alpha', version: '1.0' };
const result: BisectPhase = {
  kind: 'end',
  end: {
    kind: 'found',
    culprits: [{ mods: [A], group: false, partner: { kind: 'not_asked' } }],
    cure: 'confirmed',
    shared_partner: null,
    partner_launches: 4,
  },
};

const onOpenLogs = vi.fn();
async function open(state: BisectState, activeInstanceId = 'i1') {
  c.bisectState.mockResolvedValue(ok(state));
  render(BisectHost, {
    props: { activeInstanceId, instanceNameOf: () => 'My pack', onOpenLogs },
  });
  openBisect('i1');
  return screen.findByTestId('bisect-dialog');
}

beforeEach(() => {
  c.bisectPreview.mockResolvedValue(
    ok({
      mods: 48,
      suspects: 0,
      launches: 8,
      copy_bytes: 2048,
      needed_bytes: 4096,
      free_bytes: 1e12,
      always_on: 0,
      skipped: 0,
    }),
  );
  c.listWorlds.mockResolvedValue(
    ok([
      { folder_name: 'Old', size_bytes: 10, modified_unix_ms: 1, backup_count: 0 },
      { folder_name: 'New', size_bytes: 10, modified_unix_ms: 2, backup_count: 0 },
    ]),
  );
  c.modsListInstalled.mockResolvedValue(ok([{ sha1: 'sha-a', enabled: true }]));
  disableMods.mockResolvedValue('applied');
});
afterEach(() => {
  __resetBisectForTests();
  listeners.clear();
  modBrowserNav.value = null;
  vi.clearAllMocks();
});

describe('starting a mod search', () => {
  it('copies nothing before Start, then begins with what was chosen', async () => {
    await open({ kind: 'none' });
    await screen.findByText(/48 mods are turned on/);
    expect(c.bisectBegin).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId('bisect-symptom-misbehaves'));
    await waitFor(() =>
      expect(screen.getByTestId<HTMLInputElement>('bisect-where-world').disabled).toBe(false),
    );
    await fireEvent.click(screen.getByTestId('bisect-where-world'));
    // The world played last is offered, and the size is measured again with it.
    await waitFor(() => expect(c.bisectPreview).toHaveBeenLastCalledWith('i1', 'New'));
    await screen.findByText(/48 mods are turned on/);
    c.bisectBegin.mockResolvedValue(ok(search(ready, { answers: [], can_undo: false })));
    await fireEvent.click(screen.getByTestId('bisect-start'));
    expect(c.bisectBegin).toHaveBeenCalledWith('i1', 'misbehaves', 'New', expect.anything());
    await screen.findByTestId('bisect-launch');
  });

  it('refuses without room, and says how much is missing', async () => {
    c.bisectPreview.mockResolvedValue(
      ok({
        mods: 48,
        suspects: 0,
        launches: 8,
        copy_bytes: 2048,
        needed_bytes: 4 * 1024 ** 3,
        free_bytes: 1024 ** 3,
        always_on: 0,
        skipped: 0,
      }),
    );
    await open({ kind: 'none' });
    await screen.findByText(/4\.0+ GB needed, 1\.0+ GB free/);
    await fireEvent.click(screen.getByTestId('bisect-start'));
    expect(c.bisectBegin).not.toHaveBeenCalled();
  });

  it('keeps what was chosen when the start is refused', async () => {
    await open({ kind: 'none' });
    await fireEvent.click(screen.getByTestId('bisect-symptom-misbehaves'));
    await waitFor(() =>
      expect(screen.getByTestId<HTMLInputElement>('bisect-where-world').disabled).toBe(false),
    );
    await fireEvent.click(screen.getByTestId('bisect-where-world'));
    await screen.findByText(/48 mods are turned on/);
    c.bisectBegin.mockResolvedValue(err({ kind: 'bisect_game_running' }));
    await fireEvent.click(screen.getByTestId('bisect-start'));
    await waitFor(() => expect(c.bisectBegin).toHaveBeenCalledTimes(1));
    await screen.findByText(/48 mods are turned on/);
    await fireEvent.click(screen.getByTestId('bisect-start'));
    await waitFor(() => expect(c.bisectBegin).toHaveBeenCalledTimes(2));
    expect(c.bisectBegin).toHaveBeenLastCalledWith('i1', 'misbehaves', 'New', expect.anything());
  });

  it('starts when the free space could not be told', async () => {
    c.bisectPreview.mockResolvedValue(
      ok({
        mods: 48,
        suspects: 0,
        launches: 8,
        copy_bytes: 2048,
        needed_bytes: 4 * 1024 ** 3,
        free_bytes: null,
        always_on: 3,
        skipped: 0,
      }),
    );
    await open({ kind: 'none' });
    await screen.findByText(/3 files in the mods folder/);
    c.bisectBegin.mockResolvedValue(ok(search(ready)));
    await fireEvent.click(screen.getByTestId('bisect-start'));
    expect(c.bisectBegin).toHaveBeenCalledWith('i1', 'crash', null, expect.anything());
  });
});

describe('a test launch', () => {
  it('goes on to the running game without asking again', async () => {
    await open(search(ready));
    c.bisectLaunch.mockResolvedValue(ok(null));
    c.bisectState.mockResolvedValue(ok(search({ kind: 'running', launch })));
    await fireEvent.click(await screen.findByTestId('bisect-launch'));
    expect(c.bisectLaunch).toHaveBeenCalledWith('i1', false, expect.anything());
    await fireEvent.click(await screen.findByTestId('bisect-stop'));
    expect(c.stopInstance).toHaveBeenCalledWith('i1');
    expect(screen.queryByTestId('bisect-end')).toBeNull();
  });

  it('asks whether the game is closed when Lucerna cannot tell, and only then goes on', async () => {
    await open(search({ ...ready, interrupted: true }));
    c.bisectLaunch.mockResolvedValueOnce(err({ kind: 'bisect_ask_game_closed' }));
    await fireEvent.click(await screen.findByTestId('bisect-launch'));
    const confirm = await screen.findByRole('button', { name: /closed$/i });
    c.bisectLaunch.mockResolvedValueOnce(ok(null));
    await fireEvent.click(confirm);
    await waitFor(() =>
      expect(c.bisectLaunch).toHaveBeenLastCalledWith('i1', true, expect.anything()),
    );
  });

  it('keeps the step and says why when a launch is refused', async () => {
    await open(search(ready));
    c.bisectLaunch.mockResolvedValue(err({ kind: 'bisect_program_open' }));
    await fireEvent.click(await screen.findByTestId('bisect-launch'));
    await waitFor(() =>
      expect(screen.getByTestId('bisect-error').textContent).toMatch(/still open/),
    );
    expect(screen.getByTestId('bisect-launch')).toBeTruthy();
  });

  it('moves on by itself when the game closes', async () => {
    await open(search({ kind: 'running', launch }));
    await screen.findByTestId('bisect-stop');
    c.bisectState.mockResolvedValue(ok(search(question)));
    for (const cb of listeners.get('bisectChanged') ?? []) cb({ payload: { instance_id: 'i1' } });
    expect((await screen.findByTestId('bisect-crash')).textContent).toContain(
      'NoClassDefFoundError',
    );
  });
});

describe('answers', () => {
  it('sends the answer that was clicked', async () => {
    await open(search(question));
    c.bisectAnswer.mockResolvedValue(ok(search(ready)));
    await fireEvent.click(await screen.findByTestId('bisect-said-dont_count'));
    expect(c.bisectAnswer).toHaveBeenCalledWith('i1', 'dont_count');
    await screen.findByTestId('bisect-launch');
  });

  it('can repeat the launch instead, and take the last answer back', async () => {
    await open(search(question));
    c.bisectUndo.mockResolvedValue(ok(search(question)));
    await fireEvent.click(await screen.findByTestId('bisect-undo'));
    await waitFor(() => expect(c.bisectUndo).toHaveBeenCalledWith('i1'));
    c.bisectLaunch.mockResolvedValue(ok(null));
    await waitFor(() =>
      expect(screen.getByTestId('bisect-again').getAttribute('aria-disabled')).toBe('false'),
    );
    await fireEvent.click(screen.getByTestId('bisect-again'));
    await waitFor(() => expect(c.bisectLaunch).toHaveBeenCalled());
  });
});

describe('leaving', () => {
  it('asks before answers are lost, and only then', async () => {
    await open(search(ready));
    c.bisectFinish.mockResolvedValue(ok(null));
    await fireEvent.click(await screen.findByTestId('bisect-end'));
    expect(c.bisectFinish).not.toHaveBeenCalled();
    const dialogs = await screen.findAllByRole('dialog');
    const ask = dialogs[dialogs.length - 1] as HTMLElement;
    await fireEvent.click(within(ask).getByRole('button', { name: 'End the search' }));
    await waitFor(() => expect(bisectDialog.instanceId).toBeNull());
    expect(bisectState('i1')).toEqual({ kind: 'none' });
  });

  it('names a copy that could not be deleted', async () => {
    await open({ kind: 'unreadable' });
    c.bisectFinish.mockResolvedValue(ok('C:/data/bisect.old-1'));
    await fireEvent.click(await screen.findByTestId('bisect-end'));
    await waitFor(() => expect(pushWarning).toHaveBeenCalled());
    expect(pushWarning.mock.calls[0]?.[1]?.[0]).toContain('C:/data/bisect.old-1');
  });

  it('never shows an old state as the current one', async () => {
    await open(search(ready));
    await screen.findByTestId('bisect-launch');
    c.bisectState.mockResolvedValue(err({ kind: 'io', path: 'p', details: 'broken' }));
    for (const cb of listeners.get('bisectChanged') ?? []) cb({ payload: { instance_id: 'i1' } });
    await waitFor(() => expect(screen.getByTestId('bisect-error').textContent).toContain('broken'));
    expect(screen.queryByTestId('bisect-launch')).toBeNull();
  });
});

describe('the result', () => {
  it('turns the mod off in the instance only on a click', async () => {
    await open(search(result));
    const off = await screen.findByTestId('bisect-turn-off');
    expect(disableMods).not.toHaveBeenCalled();
    c.modsListInstalled.mockResolvedValue(ok([{ sha1: 'sha-a', enabled: false }]));
    await fireEvent.click(off);
    expect(disableMods).toHaveBeenCalledWith(
      { instanceId: 'i1', profileName: 'My pack' },
      [{ sha1: 'sha-a', name: 'Alpha' }],
      { bulk: false },
    );
    await screen.findByText('Turned off');
    expect(screen.queryByTestId('bisect-turn-off')).toBeNull();
  });

  it('shows the mod in the list and keeps the search', async () => {
    await open(search(result));
    await fireEvent.click(await screen.findByLabelText('Show Alpha in the list'));
    expect(modBrowserNav.value).toEqual({
      view: 'installed',
      locate: { sha1: 'sha-a', name: 'Alpha' },
    });
    expect(bisectDialog.instanceId).toBeNull();
    expect(c.bisectFinish).not.toHaveBeenCalled();
  });

  it('does not offer a list that belongs to another instance', async () => {
    await open(search(result), 'i2');
    await screen.findByTestId('bisect-turn-off');
    expect(screen.queryByLabelText('Show Alpha in the list')).toBeNull();
  });

  it('repeats the first launch when the problem did not show', async () => {
    await open(search({ kind: 'end', end: { kind: 'not_reproduced' } }));
    c.bisectUndo.mockResolvedValue(ok(search(question)));
    c.bisectLaunch.mockResolvedValue(ok(null));
    await fireEvent.click(await screen.findByTestId('bisect-repeat'));
    await waitFor(() => expect(c.bisectLaunch).toHaveBeenCalled());
  });
});
