import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const c = vi.hoisted(() => ({
  friendComputeUpdate: vi.fn(),
  friendApplyUpdate: vi.fn(),
  listWorldNames: vi.fn(),
}));
const toasts = vi.hoisted(() => ({ pushSuccess: vi.fn(), pushWarning: vi.fn() }));
vi.mock('$lib/ipc/bindings', () => ({ commands: c }));
vi.mock('$lib/toasts/toasts.svelte', () => toasts);
vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: ((v: unknown) => void) | null = null;
  },
}));

import FriendSetDialog from '$lib/friend/FriendSetDialog.svelte';

const ok = <T>(data: T) => ({ status: 'ok' as const, data });
const changed = { status: 'error' as const, error: { kind: 'friend_file_changed' } };
const target = (id: string, name: string) => ({
  instance_id: id,
  name,
  revision: 1,
  created_unix_ms: 1,
});
const diff = (over: object = {}) =>
  ok({
    added: ['Waystones', 'Jade'],
    updated: ['Sodium'],
    removed: [],
    replaces_own: [],
    inside: [],
    settings_taken: 0,
    settings_conflicts: 0,
    version_bump: null,
    older: false,
    same: false,
    created_unix_ms: new Date(2026, 11, 28, 12).getTime(),
    sha256: 'abc',
    ...over,
  });
const open = (over: object = {}) => {
  const props = {
    path: 'D:\\set.mrpack',
    targets: [target('i1', 'Survival')],
    unreadable: [],
    onCancel: vi.fn(),
    onSeparate: vi.fn(),
    onUpdated: vi.fn(),
    ...over,
  };
  render(FriendSetDialog, props as never);
  return props;
};
const body = () => screen.getByRole('dialog').textContent ?? '';
const go = () => screen.findByTestId('friend-set-apply');

beforeEach(() => {
  for (const f of [...Object.values(c), ...Object.values(toasts)]) f.mockReset();
  c.friendComputeUpdate.mockResolvedValue(diff());
  c.listWorldNames.mockResolvedValue(ok(['a', 'b']));
  c.friendApplyUpdate.mockResolvedValue(
    ok({ instance: { id: 'i1' }, inert_loader_jars: [], details: [], left_in: null }),
  );
});

describe('a new set from a friend', () => {
  it('lists what changes and updates with what was shown', async () => {
    const p = open();
    await go();
    expect(body()).toContain('Survival');
    expect(body()).toContain('Waystones, Jade');
    expect(body()).toContain('Sodium');
    expect(body()).not.toContain('Removed');
    expect(screen.queryByTestId('friend-set-take')).toBeNull();
    await fireEvent.click(await go());
    await waitFor(() => expect(p.onUpdated).toHaveBeenCalledWith('i1'));
    expect(c.friendApplyUpdate.mock.calls[0]?.slice(0, 5)).toEqual([
      'i1',
      'D:\\set.mrpack',
      'abc',
      false,
      false,
    ]);
    expect(toasts.pushSuccess).toHaveBeenCalledOnce();
  });

  it('backs up the worlds by default when a mod goes or Minecraft changes', async () => {
    c.friendComputeUpdate.mockResolvedValue(diff({ removed: ['Xaero'] }));
    open();
    await fireEvent.click(await go());
    await waitFor(() => expect(c.friendApplyUpdate).toHaveBeenCalled());
    expect(c.friendApplyUpdate.mock.calls[0]?.[3]).toBe(true);
  });

  it('keeps the user’s own settings unless the box is ticked', async () => {
    c.friendComputeUpdate.mockResolvedValue(diff({ settings_conflicts: 2 }));
    open();
    const box = (await screen.findByTestId('friend-set-take')) as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect(body()).toContain('2');
    await fireEvent.click(box);
    await fireEvent.click(await go());
    await waitFor(() => expect(c.friendApplyUpdate).toHaveBeenCalled());
    expect(c.friendApplyUpdate.mock.calls[0]?.[4]).toBe(true);
  });

  it('names jars no site has checked and files of the user that make room', async () => {
    c.friendComputeUpdate.mockResolvedValue(
      diff({ inside: ['own-mod.jar'], replaces_own: ['mine.jar'] }),
    );
    open();
    await go();
    expect(screen.getByTestId('friend-set-inside').textContent).toContain('own-mod.jar');
    expect(screen.getByTestId('friend-set-replaces').textContent).toContain('mine.jar');
    // Not "the mods you added stay" right under one that does not.
    expect(screen.getByTestId('friend-set-stays').textContent).toContain('the rest of');
  });

  it('has nothing to do for the file that is already in place', async () => {
    c.friendComputeUpdate.mockResolvedValue(
      diff({ same: true, added: [], updated: [], removed: [] }),
    );
    open();
    await waitFor(() => expect(body()).toContain('already'));
    expect(screen.queryByTestId('friend-set-apply')).toBeNull();
    expect(screen.getAllByRole('button').map((b) => b.textContent?.trim())).toEqual(['Close']);
  });

  it('says that an older file takes the set back', async () => {
    c.friendComputeUpdate.mockResolvedValue(diff({ older: true }));
    open();
    expect((await go()).textContent).toContain('older');
    expect(screen.getByTestId('friend-set-older').textContent).toContain('December 28');
  });

  it('with several instances compares the one that is chosen', async () => {
    open({ targets: [target('i1', 'Survival'), target('i2', 'Creative')] });
    await go();
    await fireEvent.click(screen.getByTestId('friend-set-target'));
    await fireEvent.mouseDown(await screen.findByRole('option', { name: /Creative/ }));
    await waitFor(() =>
      expect(c.friendComputeUpdate).toHaveBeenLastCalledWith('i2', 'D:\\set.mrpack'),
    );
    await fireEvent.click(await go());
    await waitFor(() => expect(c.friendApplyUpdate.mock.calls[0]?.[0]).toBe('i2'));
  });

  it('stays open with the reason when the file changed or the update failed', async () => {
    c.friendApplyUpdate.mockResolvedValue(changed);
    const p = open();
    await fireEvent.click(await go());
    await waitFor(() => expect(body()).toContain('The file changed after you opened it'));
    expect(p.onUpdated).not.toHaveBeenCalled();
    // What it was about to do is no longer true.
    expect(screen.queryByTestId('friend-set-apply')).toBeNull();
  });

  it('leads to a separate instance', async () => {
    const p = open();
    await go();
    await fireEvent.click(screen.getByTestId('friend-set-separate'));
    expect(p.onSeparate).toHaveBeenCalledOnce();
  });

  it('says when an instance could not be read: it may be the one', async () => {
    open({ unreadable: ['Broken'] });
    await go();
    expect(body()).toContain('Broken');
  });

  it('tells where the replaced files are when the Recycle Bin did not take them', async () => {
    c.friendApplyUpdate.mockResolvedValue(
      ok({ instance: { id: 'i1' }, inert_loader_jars: [], details: [], left_in: 'D:\\kept' }),
    );
    open();
    await fireEvent.click(await go());
    await waitFor(() => expect(toasts.pushWarning).toHaveBeenCalledOnce());
    expect(JSON.stringify(toasts.pushWarning.mock.calls[0])).toContain('kept');
  });
});
