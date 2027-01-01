import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

// All dependency surfaces ModpacksTab pulls in need to be mocked
// at module-eval time, ahead of the SUT import, so vitest hoists them
// into the module graph before any binding loads:
//   • `$lib/ipc/bindings` — ModpackBrowseView and the import pipeline
//     both call into `commands`.
//   • `@tauri-apps/plugin-dialog` — the "Import from file…" button opens
//     the native file dialog.
//   • `@tauri-apps/api/core` — Channel is constructed on confirmImport
//     so we stub it even though confirm isn't exercised here.
vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    modpackSearch: vi.fn().mockResolvedValue({
      status: 'ok',
      data: { hits: [], total: 0, offset: 0, limit: 20 },
    }),
    modpackSourceCaps: vi.fn().mockResolvedValue({
      status: 'ok',
      data: { needs_api_key: false, supports_server_filter: true, can_export: true },
    }),
    modsGetCurseforgeKeyStatus: vi.fn().mockResolvedValue({ status: 'ok', data: 'present' }),
    modpackInspect: vi
      .fn()
      .mockResolvedValue({ status: 'error', error: { kind: 'modpack_format_unknown' } }),
    modpackImport: vi.fn(),
    modpackFetchToTemp: vi.fn(),
    friendFindTargets: vi.fn(),
    friendComputeUpdate: vi.fn(),
    listWorldNames: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    // The data-root fallback gate the import entry points read.
    getDataLocation: vi.fn(),
  },
  events: { gpuPrefApplied: { listen: () => Promise.resolve(() => {}) } },
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/core', () => ({
  Channel: vi.fn(),
}));

// ModpacksTab has no drag-drop listener of its own: the page's single window listener routes
// drops to it (tests/window-drop-owner.test.ts), so there is no webview API to stub here.

import { commands } from '$lib/ipc/bindings';
import ModpacksTab from '$lib/modpacks/ModpacksTab.svelte';
import { dataLocation } from '$lib/settings/data-location.svelte';
import { hideTooltip, tooltipState } from '$lib/ui/tooltip/tooltip-controller.svelte';
import { revealTooltip } from './test-utils/reveal-tooltip';

describe('ModpacksTab', () => {
  afterEach(async () => {
    const { droppedModpack } = await import('$lib/settings/state.svelte');
    droppedModpack.value = null;
  });

  it('renders Browse by default', () => {
    const { getByRole } = render(ModpacksTab, {
      props: { instances: [], onInstanceCreated: () => {} },
    });
    const browseTab = getByRole('tab', { name: 'Browse' });
    expect(browseTab.getAttribute('aria-selected')).toBe('true');
  });

  it('switches to Imported on click', async () => {
    const { getByRole } = render(ModpacksTab, {
      props: { instances: [], onInstanceCreated: () => {} },
    });
    const importedTab = getByRole('tab', { name: 'Imported' });
    await fireEvent.click(importedTab);
    expect(importedTab.getAttribute('aria-selected')).toBe('true');
  });

  it('switches back to Browse with state preserved (lazy-mount + CSS-hide)', async () => {
    const { getByRole, getByTestId } = render(ModpacksTab, {
      props: { instances: [], onInstanceCreated: () => {} },
    });
    const browseTab = getByRole('tab', { name: 'Browse' });
    const importedTab = getByRole('tab', { name: 'Imported' });

    // Switch to Imported, then back to Browse.
    await fireEvent.click(importedTab);
    await fireEvent.click(browseTab);

    expect(browseTab.getAttribute('aria-selected')).toBe('true');
    // Both sub-panes remain in the DOM (one is just hidden via CSS).
    // The FileDropzone is always rendered, confirming the Browse pane
    // stayed mounted across the switch.
    expect(getByTestId('file-dropzone')).toBeTruthy();
  });

  it('renders the FileDropzone affordance', () => {
    render(ModpacksTab, { props: { instances: [], onInstanceCreated: () => {} } });
    expect(screen.getByTestId('file-dropzone')).toBeTruthy();
  });

  // The dropzone rule (DESIGN.md §14): a strip over the catalog, whose drag overlay covers the
  // content below it; an empty Imported list holds the one full drop area instead.
  it('an empty Imported list shows the full drop area; the strip and the URL import stay on Browse', async () => {
    const overlayHost = () => {
      let el = screen.getByTestId('file-dropzone-overlay').parentElement;
      while (el && !el.classList.contains('relative')) el = el.parentElement;
      return el;
    };
    render(ModpacksTab, { props: { instances: [], onInstanceCreated: () => {} } });
    expect(screen.getByTestId('file-dropzone').dataset.variant).toBe('strip');
    expect(overlayHost()?.querySelector('.overflow-y-auto')).not.toBeNull();
    await fireEvent.click(screen.getByRole('tab', { name: 'Imported' }));
    await waitFor(() => expect(screen.getByTestId('file-dropzone').dataset.variant).toBe('full'));
    expect(screen.getAllByTestId('file-dropzone')).toHaveLength(1);
    expect(screen.getByTestId('list-empty').contains(screen.getByTestId('file-dropzone'))).toBe(
      true,
    );
    expect(screen.getByTestId('modpacks-import-from-url')).toBeTruthy();
    await fireEvent.click(screen.getByRole('tab', { name: 'Browse' }));
    expect(screen.getAllByTestId('file-dropzone')).toHaveLength(1);
    expect(screen.getByTestId('file-dropzone').dataset.variant).toBe('strip');
  });

  it('renders the Source picker (with FTB) in the sub-tab row, not the filter toolbar', async () => {
    render(ModpacksTab, { props: { instances: [], onInstanceCreated: () => {} } });
    // Source is a context switch — it lives beside the Browse|Imported tabs,
    // mirroring the Add-ons tab. Modpacks include FTB as a third source.
    const sourceSelect = screen.getByTestId('browse-source-select');
    expect(sourceSelect).toBeTruthy();
    await fireEvent.click(sourceSelect);
    expect(screen.getByRole('option', { name: 'FTB' })).toBeTruthy();
  });

  it('displays a formatted error message (not [object Object]) when inspect fails', async () => {
    // modpackInspect is already mocked to return a typed error object:
    //   { status: 'error', error: { kind: 'modpack_format_unknown' } }
    // Before the fix, inspect() called String(r.error) which produced
    // "[object Object]" in the red banner. After the fix it calls
    // formatError(r.error) which returns a human-readable string.
    const { droppedModpack } = await import('$lib/settings/state.svelte');
    render(ModpacksTab, { props: { instances: [], onInstanceCreated: () => {} } });
    droppedModpack.value = '/x/pack.mrpack';
    await waitFor(() => {
      expect(vi.mocked(commands.modpackInspect)).toHaveBeenCalledWith('/x/pack.mrpack');
    });
    // The error banner should NOT contain the raw "[object Object]" string.
    await waitFor(() => {
      const banner = screen.queryByText(/\[object Object\]/);
      expect(banner).toBeNull();
    });
  });

  it('inspects a modpack handed to it via the droppedModpack rune', async () => {
    const { droppedModpack } = await import('$lib/settings/state.svelte');
    render(ModpacksTab, { props: { instances: [], onInstanceCreated: () => {} } });
    droppedModpack.value = '/x/pack.mrpack';
    await waitFor(() => {
      expect(vi.mocked(commands.modpackInspect)).toHaveBeenCalledWith('/x/pack.mrpack');
    });
    expect(droppedModpack.value).toBeNull();
  });
});

describe("ModpacksTab — a friend's file", () => {
  const summary = (share: unknown) =>
    ({
      status: 'ok',
      data: {
        format: 'modrinth',
        name: 'Set',
        version: '2',
        game_version: '1.20.1',
        loader: 'fabric',
        loader_version: '0.15.7',
        files: [],
        unresolvable: [],
        has_overrides: true,
        has_client_overrides: false,
        has_saves_in_overrides: false,
        share,
      },
      // biome-ignore lint/suspicious/noExplicitAny: mocked IPC envelope
    }) as any;
  const found = (targets: unknown[], unreadable: string[] = []) =>
    // biome-ignore lint/suspicious/noExplicitAny: mocked IPC envelope
    ({ status: 'ok', data: { targets, unreadable } }) as any;
  const mine = { instance_id: 'i1', name: 'Survival', revision: 1, created_unix_ms: 1 };
  async function drop(share: unknown) {
    vi.mocked(commands.modpackInspect).mockResolvedValueOnce(summary(share));
    const { droppedModpack } = await import('$lib/settings/state.svelte');
    render(ModpacksTab, { props: { instances: [], onInstanceCreated: () => {} } });
    droppedModpack.value = '/x/set.mrpack';
  }
  const SHARE = { share_id: 's', revision: 2, created_unix_ms: 2, inside: [] };

  it('updates the instance made from the same set, or makes a separate one', async () => {
    vi.mocked(commands.friendFindTargets).mockResolvedValue(found([mine]));
    vi.mocked(commands.friendComputeUpdate).mockResolvedValue({
      status: 'error',
      error: { kind: 'friend_file_changed' },
    });
    await drop(SHARE);
    const separate = await screen.findByTestId('friend-set-separate');
    expect(screen.getByRole('dialog').textContent).toContain('Survival');
    await fireEvent.click(separate);
    expect(screen.queryByTestId('friend-set-separate')).toBeNull();
    expect(await screen.findByRole('dialog')).toBeTruthy();
  });

  it('opens the usual picker for a set that is not here, and for a plain pack', async () => {
    vi.mocked(commands.friendFindTargets).mockClear().mockResolvedValue(found([]));
    await drop(SHARE);
    expect(await screen.findByRole('dialog')).toBeTruthy();
    expect(screen.queryByTestId('friend-set-separate')).toBeNull();
    expect(commands.friendFindTargets).toHaveBeenCalledTimes(1);
    cleanup();
    await drop(null);
    expect(await screen.findByRole('dialog')).toBeTruthy();
    expect(commands.friendFindTargets).toHaveBeenCalledTimes(1);
  });

  it('says which instances could not be checked before a second copy is made', async () => {
    vi.mocked(commands.friendFindTargets).mockResolvedValue(found([], ['Broken one']));
    await drop(SHARE);
    await screen.findByRole('dialog');
    expect(screen.getByTestId('friend-unreadable').textContent).toContain('Broken one');
  });
});

describe('ModpacksTab — data-root fallback gating (§5 disabled-reason)', () => {
  async function setFellBack(fellBack: boolean) {
    vi.mocked(commands.getDataLocation).mockResolvedValue({
      status: 'ok',
      data: { effective: 'C:\\tmp', configured: 'D:\\LucernaData', fell_back: fellBack },
      // biome-ignore lint/suspicious/noExplicitAny: mocked IPC envelope
    } as any);
    await dataLocation.refresh();
  }

  // `dataLocation` is a module singleton shared by every test in this process
  // — restore the un-gated state so a neighbour cannot inherit the fallback.
  afterEach(async () => {
    await setFellBack(false);
    hideTooltip();
  });

  it('surfaces the import-from-URL disabled reason without a native title', async () => {
    await setFellBack(true);
    const { getByTestId } = render(ModpacksTab, {
      props: { instances: [], onInstanceCreated: () => {} },
    });

    const btn = getByTestId('modpacks-import-from-url') as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
    // DESIGN.md §5: never title=. The reason lives on the wrapping span.
    expect(btn.getAttribute('title')).toBeNull();

    const wrap = btn.parentElement as HTMLElement;
    expect(wrap.tagName).toBe('SPAN');
    // Focusable while gated so a keyboard user can reach the explanation a
    // disabled button can never give them.
    expect(wrap.getAttribute('tabindex')).toBe('0');

    revealTooltip(wrap);
    expect(tooltipState.visible).toBe(true);
    expect(tooltipState.text).toBe(
      'Creating and moving instance data is disabled while the data folder is unavailable.',
    );
    // `describe: false` — supplementary info, not the button's accessible name.
    expect(wrap.hasAttribute('aria-describedby')).toBe(false);
  });

  it('drops the wrapper tabindex once importing is allowed again', async () => {
    await setFellBack(false);
    const { getByTestId } = render(ModpacksTab, {
      props: { instances: [], onInstanceCreated: () => {} },
    });
    const btn = getByTestId('modpacks-import-from-url') as HTMLButtonElement;
    expect(btn.disabled).toBe(false);
    expect((btn.parentElement as HTMLElement).hasAttribute('tabindex')).toBe(false);
  });
});
