import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// What a Play shows before the game starts (spec 2027-01-01 java-refresh §5.2).

const channels = vi.hoisted(() => ({ last: null as null | { onmessage: (p: unknown) => void } }));
vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: (p: unknown) => void = () => {};
    constructor() {
      channels.last = this;
    }
  },
}));
vi.mock('$lib/ipc/bindings', () => ({
  commands: { prepareLaunch: vi.fn(), skipLaunchPreparation: vi.fn() },
}));

import { commands } from '$lib/ipc/bindings';
import { prepareLaunch, QUIET_MS } from '$lib/launch/prepare';
import { __resetTasksForTest, taskList } from '$lib/tasks/registry.svelte';
import { dismiss, toastList } from '$lib/toasts/toasts.svelte';

const tr = ((key: string) => key) as never;
const NOTHING = { java: null, skipped: false, incomplete: false };

/** A `prepare_launch` the test answers itself. */
function held() {
  let answer!: (r: unknown) => void;
  vi.mocked(commands.prepareLaunch).mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }) as never,
  );
  return (data: unknown = NOTHING) => answer({ status: 'ok', data });
}
const tick = (step: 'java' | 'game_files', files_done = 1) =>
  channels.last?.onmessage({ step, files_done, files_total: 10, bytes_done: 0 });

describe('prepareLaunch', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    __resetTasksForTest();
    vi.mocked(commands.skipLaunchPreparation).mockResolvedValue({ status: 'ok', data: null });
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
    for (const t of toastList()) dismiss(t.id);
  });

  it('shows nothing when there is nothing to update', async () => {
    const answer = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    vi.advanceTimersByTime(QUIET_MS - 1);
    answer();
    expect(await done).toEqual(NOTHING);
    vi.advanceTimersByTime(QUIET_MS);
    expect(taskList()).toEqual([]);
    expect(toastList()).toEqual([]);
  });

  it('shows a slow check as a task, without offering to skip anything', async () => {
    const answer = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    vi.advanceTimersByTime(QUIET_MS);
    expect(taskList()).toMatchObject([
      { kind: 'game-prepare', title: 'Alpha', state: 'running', phase: null },
    ]);
    expect(toastList()).toEqual([]);
    answer();
    await done;
    expect(taskList()[0].state).toBe('ok');
  });

  it('shows a download and starts on the old Java when asked', async () => {
    const answer = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    tick('java', 4);
    expect(taskList()[0]).toMatchObject({
      phase: 'java',
      progress: { current: 4, total: 10, unit: 'files' },
    });
    const [toast] = toastList();
    expect(toast).toMatchObject({
      title: 'launch.prepare.javaTitle',
      action: { label: 'launch.prepare.javaSkip' },
    });
    toast.action?.run();
    expect(commands.skipLaunchPreparation).toHaveBeenCalledWith('a');
    answer({ ...NOTHING, skipped: true });
    await done;
    expect(taskList()[0].state).toBe('cancelled');
    expect(toastList()).toEqual([]);
  });

  // Another instance downloads the same Java, or the list of files is still on its way.
  it('offers the way out before the number of files is known', async () => {
    const answer = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    channels.last?.onmessage({ step: 'java', files_done: 0, files_total: 0, bytes_done: 0 });
    expect(taskList()[0]).toMatchObject({ phase: 'java', progress: null });
    expect(toastList()).toHaveLength(1);
    answer();
    await done;
  });

  it('keeps one toast through both downloads, and none that the user closed', async () => {
    const answer = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    tick('game_files');
    tick('java');
    expect(toastList().map((t) => t.title)).toEqual(['launch.prepare.javaTitle']);
    dismiss(toastList()[0].id);
    tick('java', 2);
    expect(toastList()).toEqual([]);
    answer();
    await done;
  });

  it('drops a second press for the same instance, not for another', async () => {
    const first = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    expect(await prepareLaunch('a', 'Alpha', tr)).toBeNull();
    const second = held();
    const other = prepareLaunch('b', 'Beta', tr);
    first();
    second();
    expect(await done).toEqual(NOTHING);
    expect(await other).toEqual(NOTHING);
    // And the same one again, once it is over.
    const again = held();
    const third = prepareLaunch('a', 'Alpha', tr);
    again();
    expect(await third).toEqual(NOTHING);
  });

  it('lets the launch go on when the command fails, refused or broken', async () => {
    vi.mocked(commands.prepareLaunch).mockResolvedValueOnce({
      status: 'error',
      error: { kind: 'instance_busy' },
    } as never);
    expect(await prepareLaunch('a', 'Alpha', tr)).toEqual(NOTHING);
    vi.mocked(commands.prepareLaunch).mockRejectedValueOnce(new Error('bridge'));
    expect(await prepareLaunch('a', 'Alpha', tr)).toEqual(NOTHING);
  });

  it('ignores a number that arrives after the answer', async () => {
    const answer = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    answer();
    await done;
    tick('java');
    expect(taskList()).toEqual([]);
    expect(toastList()).toEqual([]);
  });

  it('marks the task failed when the download did not work', async () => {
    const answer = held();
    const done = prepareLaunch('a', 'Alpha', tr);
    tick('java');
    answer({ ...NOTHING, incomplete: true });
    await done;
    expect(taskList()[0].state).toBe('failed');
  });
});
