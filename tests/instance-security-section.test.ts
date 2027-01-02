// The Security section of the Settings tab: the limit on file access, its
// folders, and what the section says when something could not be done.

import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { locale } from '$lib/i18n';
import InstanceSecuritySection from '$lib/instances/settings/InstanceSecuritySection.svelte';
import type { FileAccessInfo, InstanceWithStatus } from '$lib/ipc/bindings';

const m = vi.hoisted(() => ({
  fileAccessInfo: vi.fn(),
  setFileAccess: vi.fn(),
  setFileAccessFolders: vi.fn(),
  open: vi.fn(),
  late: vi.fn(),
  warn: vi.fn(),
}));
vi.mock('$lib/ipc/bindings', () => ({ commands: m }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: m.open }));
vi.mock('$lib/toasts/toasts.svelte', () => ({ pushWarning: m.warn }));
vi.mock('$lib/instances/settings/late-failure', () => ({ reportLateFailure: m.late }));

const info = (over: Partial<FileAccessInfo> = {}): FileAccessInfo => ({
  supported: true,
  folders: null,
  embeddium_misses_nvidia: false,
  ...over,
});
const ok = <T>(data: T) => ({ status: 'ok' as const, data });
const saved = (over: Partial<FileAccessInfo> = {}, leftovers: string[] = []) =>
  ok({ info: info(over), leftovers });
const busyError = { status: 'error' as const, error: { kind: 'instance_busy' } };

const inst = (id: string) => ({ id, name: `Name ${id}` }) as InstanceWithStatus;
const show = (over: Record<string, unknown> = {}) =>
  render(InstanceSecuritySection, { instance: inst('a'), running: false, busy: false, ...over });
const box = () => screen.findByTestId<HTMLInputElement>('security-limit');

beforeAll(() => locale.set('en'));
beforeEach(() => {
  for (const f of Object.values(m)) f.mockReset();
  m.fileAccessInfo.mockResolvedValue(ok(info()));
});

describe('the Security section', () => {
  it('turns the limit on without a question, and waits for it', async () => {
    let done: (v: unknown) => void = () => {};
    m.setFileAccess.mockReturnValue(new Promise((r) => (done = r)));
    show();
    const el = await box();
    expect(el.checked).toBe(false);
    expect(screen.queryByTestId('security-folders')).toBeNull();
    await fireEvent.click(el);
    expect(m.setFileAccess).toHaveBeenCalledWith('a', true);
    expect(el.disabled).toBe(true);
    done(saved({ folders: [] }));
    await screen.findByTestId('security-folders');
    expect(el.checked).toBe(true);
    expect(el.disabled).toBe(false);
  });

  it('asks before turning the limit off, and Cancel leaves it on', async () => {
    m.fileAccessInfo.mockResolvedValue(ok(info({ folders: [] })));
    m.setFileAccess.mockResolvedValue(saved());
    show();
    const el = await box();
    await fireEvent.click(el);
    expect(el.checked).toBe(true);
    await fireEvent.click(screen.getByText('Cancel'));
    expect(m.setFileAccess).not.toHaveBeenCalled();
    expect(el.checked).toBe(true);

    await fireEvent.click(el);
    await fireEvent.click(screen.getByTestId('security-off-confirm'));
    expect(m.setFileAccess).toHaveBeenCalledWith('a', false);
    await waitFor(() => expect(el.checked).toBe(false));
  });

  it('says why the limit could not be turned on, and leaves it off', async () => {
    m.setFileAccess.mockResolvedValue({
      status: 'error',
      error: { kind: 'isolation', problem: { kind: 'disk_without_rights', path: 'E:\\games' } },
    });
    show();
    const el = await box();
    await fireEvent.click(el);
    await waitFor(() =>
      expect(screen.getByTestId('security-change-failed').textContent).toContain('E:\\games'),
    );
    expect(el.checked).toBe(false);
  });

  it('names the places where the old rights could not be put back', async () => {
    m.fileAccessInfo.mockResolvedValue(ok(info({ folders: [] })));
    m.setFileAccess.mockResolvedValue(saved({}, ['F:\\maps']));
    show();
    await fireEvent.click(await box());
    await fireEvent.click(screen.getByTestId('security-off-confirm'));
    await waitFor(() =>
      expect(screen.getByTestId('security-leftovers').textContent).toContain('F:\\maps'),
    );
  });

  it('adds a folder for reading only, and removes one', async () => {
    const maps = { path: 'D:\\maps', write: true };
    const pics = { path: 'D:\\pics', write: false };
    m.fileAccessInfo.mockResolvedValue(ok(info({ folders: [maps] })));
    m.open.mockResolvedValue('D:\\pics');
    m.setFileAccessFolders.mockResolvedValueOnce(saved({ folders: [maps, pics] }));
    show();
    await fireEvent.click(await screen.findByTestId('security-folder-add'));
    await waitFor(() => expect(screen.getAllByTestId('security-folder')).toHaveLength(2));
    expect(m.setFileAccessFolders).toHaveBeenLastCalledWith('a', [maps, pics]);

    m.setFileAccessFolders.mockResolvedValueOnce(saved({ folders: [pics] }));
    await fireEvent.click(screen.getByLabelText('Remove D:\\maps from the list'));
    await waitFor(() => expect(screen.getAllByTestId('security-folder')).toHaveLength(1));
    expect(m.setFileAccessFolders).toHaveBeenLastCalledWith('a', [pics]);
  });

  it('changes what the game may do in one folder', async () => {
    const maps = { path: 'D:\\maps', write: false };
    const pics = { path: 'D:\\pics', write: false };
    m.fileAccessInfo.mockResolvedValue(ok(info({ folders: [maps, pics] })));
    m.setFileAccessFolders.mockResolvedValue(saved({ folders: [{ ...maps, write: true }, pics] }));
    show();
    const row = (await screen.findAllByTestId('security-folder'))[0];
    await fireEvent.click(within(row).getByLabelText('Access to D:\\maps'));
    await fireEvent.mouseDown(screen.getByRole('option', { name: 'Read and change' }));
    expect(m.setFileAccessFolders).toHaveBeenCalledTimes(1);
    expect(m.setFileAccessFolders).toHaveBeenCalledWith('a', [{ ...maps, write: true }, pics]);
  });

  it('is locked while the game runs, and says so', async () => {
    m.fileAccessInfo.mockResolvedValue(ok(info({ folders: [{ path: 'D:\\maps', write: false }] })));
    show({ running: true });
    expect((await box()).disabled).toBe(true);
    expect(screen.getByTestId<HTMLButtonElement>('security-folder-add').disabled).toBe(true);
    expect(screen.getByTestId<HTMLButtonElement>('security-folder-remove').disabled).toBe(true);
    expect(screen.getByTestId('security-locked').textContent).toContain('Stop the game');
  });

  it('warns about Embeddium on an NVIDIA card only while the limit is on', async () => {
    m.fileAccessInfo.mockResolvedValue(ok(info({ embeddium_misses_nvidia: true })));
    const { unmount } = show();
    await box();
    expect(screen.queryByTestId('security-embeddium')).toBeNull();
    unmount();
    m.fileAccessInfo.mockResolvedValue(ok(info({ folders: [], embeddium_misses_nvidia: true })));
    show();
    expect((await screen.findByTestId('security-embeddium')).textContent).toContain('NVIDIA');
  });

  it('is absent where the limit does not exist', async () => {
    m.fileAccessInfo.mockResolvedValue(ok(info({ supported: false })));
    show();
    await waitFor(() => expect(m.fileAccessInfo).toHaveBeenCalled());
    await Promise.resolve();
    await waitFor(() => expect(screen.queryByTestId('settings-security')).toBeNull());
  });

  it('lets a limit that came from Windows be turned off elsewhere', async () => {
    m.fileAccessInfo.mockResolvedValue(ok(info({ supported: false, folders: [] })));
    m.setFileAccess.mockResolvedValue(saved({ supported: false }));
    show();
    const el = await box();
    expect(screen.getByText(/only on Windows/)).toBeTruthy();
    expect(screen.queryByTestId('security-folders')).toBeNull();
    await fireEvent.click(el);
    await fireEvent.click(screen.getByTestId('security-off-confirm'));
    await waitFor(() => expect(screen.queryByTestId('settings-security')).toBeNull());
  });

  it('says it could not find out, instead of showing the limit as off', async () => {
    m.fileAccessInfo.mockResolvedValueOnce(busyError);
    show();
    await screen.findByTestId('security-load-failed');
    expect(screen.queryByTestId('security-limit')).toBeNull();
    await fireEvent.click(screen.getByTestId('security-retry'));
    await box();
  });

  it('reports a failure that lands after the user went to another instance', async () => {
    let done: (v: unknown) => void = () => {};
    m.setFileAccess.mockReturnValue(new Promise((r) => (done = r)));
    const { rerender } = show();
    await fireEvent.click(await box());
    await rerender({ instance: inst('b') });
    await waitFor(async () => expect((await box()).disabled).toBe(false));
    done(busyError);
    await waitFor(() => expect(m.late).toHaveBeenCalledTimes(1));
    expect(m.late.mock.calls[0][0]).toBe('Name a');
    expect(screen.getByTestId('security-change-failed').textContent?.trim()).toBe('');
  });

  it('names what is left over also after another instance was opened', async () => {
    m.fileAccessInfo.mockResolvedValue(ok(info({ folders: [] })));
    let done: (v: unknown) => void = () => {};
    m.setFileAccess.mockReturnValue(new Promise((r) => (done = r)));
    const view = show();
    await fireEvent.click(await box());
    await fireEvent.click(screen.getByTestId('security-off-confirm'));
    await view.rerender({ instance: inst('b') });
    done(saved({}, ['C:/left']));
    await waitFor(() => expect(m.warn).toHaveBeenCalledTimes(1));
    expect(m.warn.mock.calls[0][0]).toContain('Name a');
    expect(m.warn.mock.calls[0][1]).toEqual(['C:/left']);
  });
});
