// A start refused because the limit on file access could not be kept, and the
// notes of the dialogs that make something without the limit.

import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { locale } from '$lib/i18n';
import LimitNotCarried from '$lib/instances/LimitNotCarried.svelte';
import type { FolderRefusal, IsolationProblem } from '$lib/ipc/bindings';
import { formatError } from '$lib/ipc/format-error';
import LaunchRefusedDialog from '$lib/launch/LaunchRefusedDialog.svelte';

const m = vi.hoisted(() => ({ fileAccessInfo: vi.fn() }));
vi.mock('$lib/ipc/bindings', () => ({ commands: m }));

beforeEach(() => {
  locale.set('en');
  m.fileAccessInfo.mockReset();
});

const REFUSALS: FolderRefusal[] = [
  'not_a_folder',
  'drive_root',
  'profile',
  'app_data',
  'system',
  'launcher_data',
  'contains_protected',
  'already_listed',
];
const PROBLEMS: IsolationProblem[] = [
  { kind: 'unsupported_os' },
  { kind: 'disk_without_rights', path: 'P:\\x' },
  { kind: 'cannot_apply', path: 'P:\\x', details: 'os error 5' },
  { kind: 'not_effective', links: false },
  { kind: 'not_effective', links: true },
  { kind: 'linked_folder', folder: 'saves', target: 'P:\\x' },
  { kind: 'mods_linked', target: 'P:\\x' },
  { kind: 'java_unreadable', path: 'P:\\x' },
  { kind: 'record_unreadable', path: 'P:\\x', details: 'os error 5' },
  ...REFUSALS.map((reason) => ({ kind: 'folder_refused' as const, path: 'P:\\x', reason })),
];

describe('a refused start', () => {
  it.each(['en', 'ru'])('words every reason in %s and names its place', (lang) => {
    locale.set(lang);
    const said = PROBLEMS.map((problem) => formatError({ kind: 'isolation', problem }));
    expect(new Set(said).size).toBe(PROBLEMS.length);
    PROBLEMS.forEach((p, i) => {
      expect(said[i]).not.toMatch(/errors\.|\{|undefined/);
      if ('path' in p || 'target' in p) expect(said[i]).toContain('P:\\x');
      if ('details' in p) expect(said[i]).toContain('os error 5');
    });
  });

  it('offers the settings and no way to start anyway', async () => {
    const onClose = vi.fn();
    const onOpenSettings = vi.fn();
    render(LaunchRefusedDialog, {
      problem: { kind: 'linked_folder', folder: 'saves', target: 'D:\\worlds' },
      onClose,
      onOpenSettings,
    });
    expect(screen.getByTestId('launch-refused-reason').textContent).toContain('D:\\worlds');
    expect(screen.getAllByRole('button').map((b) => b.textContent?.trim())).toEqual([
      'Close',
      'Open settings',
    ]);
    await fireEvent.click(screen.getByTestId('launch-refused-settings'));
    expect(onOpenSettings).toHaveBeenCalledOnce();
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe('the note that a copy has no limit', () => {
  const data = (folders: unknown) => ({
    status: 'ok',
    data: { supported: true, folders, embeddium_misses_nvidia: false },
  });
  it('shows only for an instance with the limit on', async () => {
    m.fileAccessInfo.mockImplementation((id: string) =>
      Promise.resolve(data(id === 'limited' ? [] : null)),
    );
    const { rerender } = render(LimitNotCarried, { instanceId: 'free', text: 'NOTE' });
    await waitFor(() => expect(m.fileAccessInfo).toHaveBeenCalledWith('free'));
    expect(screen.queryByText('NOTE')).toBeNull();
    await rerender({ instanceId: 'limited' });
    expect(await screen.findByText('NOTE')).toBeTruthy();
    await rerender({ instanceId: 'free' });
    await waitFor(() => expect(screen.queryByText('NOTE')).toBeNull());
  });
});
