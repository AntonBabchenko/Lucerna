import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  commands: {
    friendPreview: vi.fn(),
    friendSave: vi.fn(),
    friendConnectBuild: vi.fn(),
    modsListInstalled: vi.fn(),
    modsEnable: vi.fn(),
  },
  save: vi.fn(),
  installModWithDeps: vi.fn(),
  pushSuccess: vi.fn(),
  pushWarning: vi.fn(),
}));
vi.mock('$lib/ipc/bindings', () => ({ commands: m.commands }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ save: m.save }));
vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: ((v: unknown) => void) | null = null;
  },
}));
vi.mock('$lib/tasks/adapters/mod-install', () => ({ installModWithDeps: m.installModWithDeps }));
vi.mock('$lib/toasts/toasts.svelte', () => ({
  pushSuccess: m.pushSuccess,
  pushWarning: m.pushWarning,
}));

import PlayWithFriendDialog from '$lib/friend/PlayWithFriendDialog.svelte';

const ok = <T>(data: T) => ({ status: 'ok' as const, data });
const offline = { status: 'error' as const, error: { kind: 'io', path: 'net', details: 'down' } };
const build = { version_id: 'v1', version_number: '2.1.3', beta: false };
const WIFI = 'RTWpcTBp';
const E4MC = 'qANg5Jrr';
const E4ALL = 'fB1gJLGX';
const row = (project_id: string, enabled = true) => ({
  sha1: `sha-${project_id}`,
  source: 'modrinth',
  project_id,
  enabled,
});
const preview = (over: object = {}) =>
  ok({ mods: 48, inside: [], has_resourcepacks: true, has_shaderpacks: false, ...over });
const instance = (over: object = {}) => ({
  id: 'i1',
  name: 'Мир: 1/2',
  mc_version: '26.2',
  loader: 'fabric',
  loader_version: '0.16.9',
  ...over,
});
const open = (over: object = {}) => {
  const onClose = vi.fn();
  const onSaved = vi.fn();
  render(PlayWithFriendDialog, { instance: instance(over) as never, onClose, onSaved });
  return { onClose, onSaved };
};
const mod = (id: string) => screen.findByTestId(`friend-mod-${id}`);
const text = (id: string) => screen.getByTestId(id).textContent ?? '';
const ready = () => waitFor(() => expect(text('friend-set')).toContain('48 mods'));

beforeEach(() => {
  for (const f of [...Object.values(m.commands), m.save, m.installModWithDeps]) f.mockReset();
  m.pushSuccess.mockReset();
  m.pushWarning.mockReset();
  m.commands.friendPreview.mockResolvedValue(preview());
  m.commands.friendConnectBuild.mockResolvedValue(ok(build));
  m.commands.modsListInstalled.mockResolvedValue(ok([]));
  m.commands.modsEnable.mockResolvedValue(ok(null));
  m.installModWithDeps.mockResolvedValue(ok({ details: [] }));
});

describe('connecting', () => {
  it('offers the direct mod first and installs the build the backend chose', async () => {
    open();
    const card = await mod('mcwifipnp');
    const install = await within(card).findByRole('button', { name: 'Install' });
    m.commands.modsListInstalled.mockResolvedValue(ok([row(WIFI)]));
    await fireEvent.click(install);
    expect(m.installModWithDeps).toHaveBeenCalledWith(
      'i1',
      'LAN World Plug-n-Play',
      { source: 'modrinth', project_id: WIFI, version_id: 'v1' },
      [],
    );
    // Read from the instance, not assumed from the click.
    await waitFor(() => expect(card.textContent).toContain('Installed'));
  });

  it('asks about the other mods only when they are looked at', async () => {
    open();
    await mod('mcwifipnp');
    await waitFor(() => expect(m.commands.friendConnectBuild).toHaveBeenCalledTimes(1));
    await fireEvent.click(screen.getByTestId('friend-other-ways'));
    await mod('e4mc');
    await mod('e4all');
    expect(m.commands.friendConnectBuild.mock.calls.map((c) => c[1]).sort()).toEqual(
      [WIFI, E4MC, E4ALL].sort(),
    );
  });

  it('for a friend without a licence leaves e4mc out and warns about open doors', async () => {
    open();
    await mod('mcwifipnp');
    expect(screen.queryByTestId('friend-no-licence')).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'No' }));
    expect(text('friend-no-licence')).toContain('whitelist');
    expect(text('friend-steps')).toContain('UUID Fixer');
    await fireEvent.click(screen.getByTestId('friend-other-ways'));
    await mod('e4all');
    expect(screen.queryByTestId('friend-mod-e4mc')).toBeNull();
  });

  it('tells a failed question from an empty answer, and asks again', async () => {
    m.commands.friendConnectBuild.mockResolvedValue(offline);
    open();
    const card = await mod('mcwifipnp');
    const retry = await within(card).findByRole('button', { name: 'Retry' });
    expect(card.textContent).toContain('down');
    expect(card.textContent).not.toContain('no build');
    m.commands.friendConnectBuild.mockResolvedValue(ok(null));
    await fireEvent.click(retry);
    await waitFor(() => expect(card.textContent).toContain('has no build for Minecraft 26.2'));
  });

  it('switches on a mod that is here but off', async () => {
    m.commands.modsListInstalled.mockResolvedValue(ok([row(WIFI, false)]));
    open();
    const card = await mod('mcwifipnp');
    await fireEvent.click(await within(card).findByRole('button', { name: 'Turn on' }));
    expect(m.commands.modsEnable).toHaveBeenCalledWith('i1', `sha-${WIFI}`);
  });

  it('describes the game for the mod that is installed', async () => {
    m.commands.modsListInstalled.mockResolvedValue(ok([row(E4ALL)]));
    open();
    await waitFor(() => expect(text('friend-steps')).toContain('e4all invite'));
    await fireEvent.click(screen.getByTestId('friend-other-ways'));
    expect((await mod('e4mc')).textContent).toContain('Remove e4all first');
  });

  it('says that these mods need a loader, and offers none', async () => {
    open({ loader: 'vanilla', loader_version: null });
    expect((await screen.findByTestId('friend-needs-loader')).textContent).toContain('loader');
    expect(screen.queryByTestId('friend-mod-mcwifipnp')).toBeNull();
    expect(m.commands.friendConnectBuild).not.toHaveBeenCalled();
  });

  it('shows that the installed mods could not be read, instead of offering an install', async () => {
    m.commands.modsListInstalled.mockResolvedValue(offline);
    open();
    const card = await mod('mcwifipnp');
    await waitFor(() => expect(card.textContent).toContain('down'));
    expect(within(card).queryByRole('button', { name: 'Install' })).toBeNull();
  });
});

describe('the file for a friend', () => {
  it('names the jars that lie inside and warns about keys', async () => {
    m.commands.friendPreview.mockResolvedValue(preview({ inside: ['Own mod', 'Other'] }));
    open();
    await waitFor(() => expect(text('friend-set')).toContain('48 mods'));
    expect(text('friend-set')).toContain('Own mod, Other');
    expect(text('friend-set')).toContain('API keys');
    expect(screen.getByLabelText('Resource packs')).toBeTruthy();
    expect(screen.queryByLabelText('Shader packs')).toBeNull();
  });

  it('saves with the options that were ticked', async () => {
    m.save.mockResolvedValue('D:\\set.mrpack');
    m.commands.friendSave.mockResolvedValue(
      ok({ path: 'D:\\set.mrpack', inside: [], remembered: true }),
    );
    const { onSaved, onClose } = open();
    await fireEvent.click(await screen.findByLabelText('Resource packs'));
    await fireEvent.click(screen.getByTestId('friend-save'));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(m.commands.friendSave.mock.calls[0]?.slice(0, 3)).toEqual([
      'i1',
      { include_resourcepacks: true, include_shaderpacks: false },
      'D:\\set.mrpack',
    ]);
    // A name Windows accepts, with the instance's own letters kept.
    expect(m.save.mock.calls[0]?.[0].defaultPath).toMatch(/^Мир_ 1_2 \d{4}-\d{2}-\d{2}\.mrpack$/);
    expect(m.pushSuccess).toHaveBeenCalledOnce();
    expect(m.pushWarning).not.toHaveBeenCalled();
    // The steps for the game are still needed.
    expect(onClose).not.toHaveBeenCalled();
  });

  it('does nothing when the file dialog is cancelled', async () => {
    m.save.mockResolvedValue(null);
    const { onSaved } = open();
    await ready();
    await fireEvent.click(screen.getByTestId('friend-save'));
    await waitFor(() => expect(m.save).toHaveBeenCalled());
    expect(m.commands.friendSave).not.toHaveBeenCalled();
    expect(onSaved).not.toHaveBeenCalled();
  });

  it('says so when the file is good but changes will not be tracked', async () => {
    m.save.mockResolvedValue('D:\\set.mrpack');
    m.commands.friendSave.mockResolvedValue(
      ok({ path: 'D:\\set.mrpack', inside: [], remembered: false }),
    );
    open();
    await ready();
    await fireEvent.click(screen.getByTestId('friend-save'));
    await waitFor(() => expect(m.pushWarning).toHaveBeenCalledOnce());
  });

  it('keeps the window and shows the reason when saving fails', async () => {
    m.save.mockResolvedValue('D:\\set.mrpack');
    m.commands.friendSave.mockResolvedValue(offline);
    const { onSaved } = open();
    await ready();
    await fireEvent.click(screen.getByTestId('friend-save'));
    await waitFor(() => expect(text('friend-set')).toContain('down'));
    expect(onSaved).not.toHaveBeenCalled();
  });

  it('saves only after it has said what goes into the file', async () => {
    let answer: (v: unknown) => void = () => {};
    m.commands.friendPreview.mockReturnValue(new Promise((r) => (answer = r)));
    open();
    const button = await screen.findByTestId<HTMLButtonElement>('friend-save');
    expect(button.disabled).toBe(true);
    answer(preview());
    await waitFor(() => expect(button.disabled).toBe(false));
  });

  it('offers to ask again when the sites did not answer', async () => {
    m.commands.friendPreview.mockResolvedValue(offline);
    open();
    await waitFor(() => expect(text('friend-set')).toContain('down'));
    expect(screen.getByTestId<HTMLButtonElement>('friend-save').disabled).toBe(true);
    m.commands.friendPreview.mockResolvedValue(preview());
    await fireEvent.click(within(screen.getByTestId('friend-set')).getByText('Retry'));
    await waitFor(() => expect(text('friend-set')).toContain('48 mods'));
  });
});
