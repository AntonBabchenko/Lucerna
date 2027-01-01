import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { friendStatus } = vi.hoisted(() => ({ friendStatus: vi.fn() }));
vi.mock('$lib/ipc/bindings', () => ({ commands: { friendStatus } }));

import PlayWithFriendCard from '$lib/friend/PlayWithFriendCard.svelte';

const ok = (over: object = {}) => ({
  status: 'ok' as const,
  data: {
    last: { at_unix_ms: new Date(2026, 11, 28, 12).getTime(), version: '2026.12.28' },
    added: 0,
    removed: 0,
    updated: 0,
    version_changed: false,
    ...over,
  },
});
const show = (over: object = {}) =>
  render(PlayWithFriendCard, { instanceId: 'i1', refresh: '0', onOpen: () => {}, ...over });
const card = () => screen.getByTestId('overview-friend');

beforeEach(() => {
  friendStatus.mockReset();
  friendStatus.mockResolvedValue(ok());
});

describe('the card for playing with a friend', () => {
  it('says what it is for before the first file', async () => {
    friendStatus.mockResolvedValue(ok({ last: null }));
    show();
    await waitFor(() => expect(card().textContent).toContain('the same mods'));
    expect(card().textContent).not.toContain('changed');
  });

  it('dates the last file and is calm when nothing changed', async () => {
    show();
    await waitFor(() => expect(card().textContent).toContain('December 28'));
    expect(screen.queryByTestId('overview-friend-changed')).toBeNull();
  });

  it('names every kind of change, and only those that happened', async () => {
    friendStatus.mockResolvedValue(ok({ added: 2, removed: 1 }));
    show();
    const line = await screen.findByTestId('overview-friend-changed');
    expect(line.textContent?.trim()).toBe(
      'The set has changed since: 2 mods added, 1 mod removed.',
    );
  });

  it('says so when Minecraft or the loader changed', async () => {
    friendStatus.mockResolvedValue(ok({ updated: 1, version_changed: true }));
    show();
    const line = await screen.findByTestId('overview-friend-changed');
    expect(line.textContent?.trim()).toBe(
      'The set has changed since: 1 mod updated, another Minecraft or loader version.',
    );
  });

  it('shows why it cannot tell, and still opens the window', async () => {
    friendStatus.mockResolvedValue({
      status: 'error',
      error: { kind: 'io', path: 'share.json', details: 'denied' },
    });
    const onOpen = vi.fn();
    show({ onOpen });
    await waitFor(() => expect(card().textContent).toContain('denied'));
    expect(card().textContent).not.toContain('the same mods');
    await fireEvent.click(screen.getByTestId('overview-friend-open'));
    expect(onOpen).toHaveBeenCalledOnce();
  });

  it('reads again when the mods change, and never shows another instance’s answer', async () => {
    const view = show();
    await waitFor(() => expect(card().textContent).toContain('December 28'));
    friendStatus.mockResolvedValue(ok({ added: 1 }));
    await view.rerender({ refresh: '1' });
    await screen.findByTestId('overview-friend-changed');

    let answer: (v: unknown) => void = () => {};
    friendStatus.mockReturnValue(new Promise((r) => (answer = r)));
    await view.rerender({ instanceId: 'i2' });
    expect(screen.queryByTestId('overview-friend-changed')).toBeNull();
    expect(card().textContent).not.toContain('December 28');
    answer(ok({ last: null }));
    await waitFor(() => expect(card().textContent).toContain('the same mods'));
  });
});
