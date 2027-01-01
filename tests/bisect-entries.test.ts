// Where a mod search can be started or continued from (spec 2027-01-01 §9).
import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { BisectState } from '$lib/ipc/bindings';

const readState = vi.hoisted(() => vi.fn());
vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    modpacksCheckUpdates: vi.fn(),
    bisectState: readState,
    friendStatus: vi.fn(async () => ({
      status: 'ok',
      data: { last: null, added: 0, removed: 0, updated: 0, version_changed: false },
    })),
  },
}));

import { __resetBisectForTests, bisectDialog, refreshBisect } from '$lib/bisect/bisect.svelte';
import { markSeen } from '$lib/onboarding/contextual-tours';
import OverviewTab from '$lib/overview/OverviewTab.svelte';

const props = (over: Record<string, unknown> = {}) => ({
  activeInstance: {
    id: 'i1',
    name: 'Skyblock',
    mc_version: '1.21.1',
    loader: 'fabric' as const,
    loader_version: '0.16.5',
    max_heap_mb: 2048,
    min_heap_mb: null,
    extra_jvm_args: '',
    created_unix_ms: null,
    ready: true,
    has_icon: false,
    mrpack_name: null,
    mrpack_version: null,
    mrpack_project_id: null,
    mrpack_source: null,
    mrpack_summary: null,
    mrpack_version_id: null,
    integrity: null,
    imported_from: null,
    created_from_server: null,
    java: null,
    from_friend: false,
  },
  installedStats: { total: 18, enabled: 18, disabled: 0 },
  playtime: {
    total_seconds: 0,
    session_count: 0,
    last_session_seconds: 0,
    last_session_unix_ms: null,
  },
  incompatibleCount: 0,
  missingModsCount: 0,
  running: false,
  installing: false,
  exited: { code: 1, user_requested: false, log_path: 'l' },
  installError: null,
  modsError: null,
  errors: { listAccounts: null, remove: null, instances: null, versions: null },
  onOpenSettings: () => {},
  onExport: () => {},
  onOpenPackDrawer: () => {},
  onNavInstalled: () => {},
  onNavBrowse: () => {},
  onDismissError: () => {},
  onDismissInstallError: () => {},
  onDismissModsError: () => {},
  onOpenLogs: () => {},
  onOpenServers: () => {},
  onOpenLocalization: () => {},
  l10nLang: 'ru_ru',
  ...over,
});

const show = (over: Record<string, unknown> = {}) => {
  markSeen('overview');
  return render(OverviewTab, { props: props(over) as never });
};

afterEach(() => {
  __resetBisectForTests();
  vi.clearAllMocks();
});

describe('the way into a mod search on the Overview', () => {
  it('is offered after a crash', async () => {
    readState.mockResolvedValue({ status: 'ok', data: { kind: 'none' } satisfies BisectState });
    show();
    await fireEvent.click(screen.getByTestId('overview-find-breaking'));
    expect(bisectDialog.instanceId).toBe('i1');
  });

  it('is not offered after a stop, a normal close, or with no mod on', () => {
    for (const over of [
      { exited: { code: 1, user_requested: true, log_path: 'l' } },
      { exited: { code: 0, user_requested: false, log_path: 'l' } },
      { exited: null },
      { installedStats: { total: 3, enabled: 0, disabled: 3 } },
      { installedStats: null },
    ]) {
      const { unmount } = show(over);
      expect(screen.queryByTestId('overview-find-breaking')).toBeNull();
      unmount();
    }
  });

  it('becomes a line while a search is not ended', async () => {
    readState.mockResolvedValue({
      status: 'ok',
      data: { kind: 'unreadable' } satisfies BisectState,
    });
    await refreshBisect('i1');
    show({ exited: null });
    expect(screen.getByTestId('overview-bisect').textContent).toMatch(/isn't finished/);
    expect(screen.queryByTestId('overview-find-breaking')).toBeNull();
  });
});
