import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

const openUrlMock = vi.fn().mockResolvedValue(undefined);
vi.mock('@tauri-apps/plugin-opener', () => ({
  openUrl: (url: string) => openUrlMock(url),
}));

// Mocks declared before SUT import so vitest hoists them ahead of
// the module graph. All commands return the tauri-specta
// `{ status, data | error }` shape — see typedError in bindings.ts.
//
// Surfaces:
//   - `modsListInstalled`: IPC the drawer hits at mount to populate
//     the Mods section.
//   - `modsProjects`: batched project lookup (grouped by source) used
//     to recover display names ("Xaero's Minimap" instead of
//     "25.3.14") — same batch shape as installed-data.svelte.ts.
//   - `modpackStatus`: pack-origin snapshot + live diff so the drawer
//     can badge each row by provenance and surface a Removed-from-
//     pack section. Default mock returns `{ data: null }` so tests
//     that don't care about provenance behave like a no-origin
//     instance (manually created or pre-bundle-2 import).
//   - `modpackRestoreFile`: re-install path triggered from the
//     Removed-from-pack Restore button.
//   - `deleteInstance`: fired from the confirm overlay's red button.
//   - `modpackFetchToTemp` / `modpackComputeUpdate`: the update flow's
//     prepare step, behind the update banner's Update button.
//
// Tests override these via `vi.mocked(...).mockResolvedValueOnce(...)`
// per-case where the defaults aren't enough.
vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    modsListInstalled: vi.fn().mockResolvedValue({
      status: 'ok',
      data: [
        {
          filename: 'sodium.jar',
          sha1: 'a',
          name: 'Sodium',
          version_number: '0.5.8',
          source: 'modrinth',
          project_id: 'p1',
          version_id: 'v1',
          installed_at: '',
          enabled: true,
        },
        {
          filename: 'lithium.jar',
          sha1: 'b',
          name: 'Lithium',
          version_number: '0.11.2',
          source: 'modrinth',
          project_id: 'p2',
          version_id: 'v2',
          installed_at: '',
          enabled: false,
        },
      ],
    }),
    modsProjects: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    modpackStatus: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    modpackRestoreFile: vi.fn().mockResolvedValue({
      status: 'ok',
      data: {
        filename: 'restored.jar',
        sha1: 'restored',
        name: 'Restored',
        source: 'modrinth',
        project_id: 'pr',
        version_id: 'vr',
        version_number: '',
        installed_at: '',
        enabled: true,
      },
    }),
    deleteInstance: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    modpackUpdateStatus: vi.fn().mockResolvedValue({ status: 'ok', data: { kind: 'up_to_date' } }),
    modpackFetchToTemp: vi.fn().mockResolvedValue({ status: 'ok', data: '/tmp/pack.mrpack' }),
    modpackComputeUpdate: vi.fn().mockResolvedValue({
      status: 'ok',
      data: {
        added: [],
        removed: [],
        updated: [],
        new_version_number: '2.0.0',
        version_bump: null,
      },
    }),
    modsDisable: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    // The guarded disable asks first; nothing depends on the inert jar, so the
    // safe flip order names just the target.
    modsRemovalImpact: vi.fn().mockImplementation(async (_i: string, sha1s: string[]) => ({
      status: 'ok',
      data: { dependents: [], order: sha1s },
    })),
  },
  events: {
    modInstalled: { listen: () => Promise.resolve(() => {}) },
    modUninstalled: { listen: () => Promise.resolve(() => {}) },
    modsReconciled: { listen: () => Promise.resolve(() => {}) },
    gpuPrefApplied: { listen: () => Promise.resolve(() => {}) },
  },
}));

import type { InstanceWithStatus, ModSource, PackOriginFile } from '$lib/ipc/bindings';
import { commands } from '$lib/ipc/bindings';
import ImportedDetailDrawer from '$lib/modpacks/ImportedDetailDrawer.svelte';

// Factory keeps the per-test setup short. Tests override mrpack_summary,
// mrpack_project_id, and mrpack_source to exercise the conditional
// rendering branches in the drawer (description, source link).
function instance(overrides: Partial<InstanceWithStatus> = {}): InstanceWithStatus {
  return {
    id: 'i1',
    name: 'My Instance',
    mc_version: '1.20.1',
    loader: 'fabric',
    loader_version: '0.15.7',
    max_heap_mb: 2048,
    min_heap_mb: null,
    extra_jvm_args: '',
    created_unix_ms: Date.now() - 86400000,
    ready: true,
    has_icon: false,
    mrpack_name: 'Cool Pack',
    mrpack_version: '1.0',
    mrpack_project_id: 'ABC123',
    mrpack_source: 'modrinth' as ModSource,
    mrpack_summary: 'A pack about being cool.',
    mrpack_version_id: null,
    integrity: null,
    imported_from: null,
    created_from_server: null,
    from_friend: false,
    java: null,
    ...overrides,
  };
}

describe('ImportedDetailDrawer', () => {
  it('renders pack name, version, and format badge', () => {
    const { getByRole, container } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const heading = getByRole('heading', { level: 3 });
    expect(heading.textContent).toContain('Cool Pack');
    expect(container.textContent).toContain('v1.0');
    expect(container.textContent).toContain('Modrinth .mrpack');
  });

  // Plan §5b V2: a version with its own «v» is not given a second one (displayVersion).
  it('never doubles the «v» of a version that has its own', () => {
    const { container } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ mrpack_version: 'v1.0' }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    expect(container.textContent).toContain('v1.0');
    expect(container.textContent).not.toContain('vv');
  });

  it('renders description when mrpack_summary is non-null', () => {
    const { getByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    expect(getByTestId('imported-detail-summary').textContent).toContain(
      'A pack about being cool.',
    );
  });

  it('hides description when mrpack_summary is null', () => {
    const { queryByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ mrpack_summary: null }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    expect(queryByTestId('imported-detail-summary')).toBeNull();
  });

  it('renders Modrinth source link with /modpack/<id> path', async () => {
    const { getByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ mrpack_source: 'modrinth', mrpack_project_id: 'XYZ789' }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    // Source link is now a <button> routing through the Tauri opener plugin.
    const link = getByTestId('imported-detail-source-link') as HTMLButtonElement;
    expect(link.tagName).toBe('BUTTON');
    expect(link.getAttribute('href')).toBeNull();
    expect(link.textContent).toContain('Modrinth');
    // Clicking must invoke openUrl with the correct Modrinth modpack URL.
    openUrlMock.mockClear();
    await fireEvent.click(link);
    await vi.waitFor(() => {
      expect(openUrlMock).toHaveBeenCalledWith('https://modrinth.com/modpack/XYZ789');
    });
  });

  it('renders CurseForge source link with /projects/<id> path', async () => {
    const { getByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ mrpack_source: 'curseforge', mrpack_project_id: '12345' }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    // Source link is now a <button> routing through the Tauri opener plugin.
    const link = getByTestId('imported-detail-source-link') as HTMLButtonElement;
    expect(link.tagName).toBe('BUTTON');
    expect(link.getAttribute('href')).toBeNull();
    expect(link.textContent).toContain('CurseForge');
    // Clicking must invoke openUrl with the correct CurseForge projects URL.
    openUrlMock.mockClear();
    await fireEvent.click(link);
    await vi.waitFor(() => {
      expect(openUrlMock).toHaveBeenCalledWith('https://www.curseforge.com/projects/12345');
    });
  });

  it('renders the mod list after modsListInstalled resolves', async () => {
    const { getByTestId, findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const list = await findByTestId('imported-detail-mods-list');
    expect(list.textContent).toContain('Sodium');
    expect(list.textContent).toContain('Lithium');
    // Loading-state node is gone once the promise resolves.
    expect(() => getByTestId('imported-detail-mods-loading')).toThrow();
  });

  it('renders empty-state when modsListInstalled returns []', async () => {
    vi.mocked(commands.modsListInstalled).mockResolvedValueOnce({
      status: 'ok',
      data: [],
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ id: 'empty' }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const empty = await findByTestId('imported-detail-mods-empty');
    expect(empty.textContent).toContain('No mods installed');
  });

  it('Open instance click fires onOpenInstance(id)', async () => {
    const onOpenInstance = vi.fn();
    const { getByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ id: 'open-me' }),
        onClose: () => {},
        onOpenInstance,
        onDeleted: () => {},
      },
    });
    await fireEvent.click(getByTestId('imported-detail-open'));
    expect(onOpenInstance).toHaveBeenCalledWith('open-me');
  });

  it('Delete → Cancel hides the confirm overlay without calling deleteInstance', async () => {
    vi.mocked(commands.deleteInstance).mockClear();
    const { getByTestId, queryByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    await fireEvent.click(getByTestId('imported-detail-delete'));
    // Confirm modal is now visible.
    expect(getByTestId('imported-detail-delete-cancel')).toBeTruthy();
    await fireEvent.click(getByTestId('imported-detail-delete-cancel'));
    // Modal gone, no IPC call.
    expect(queryByTestId('imported-detail-delete-cancel')).toBeNull();
    expect(commands.deleteInstance).not.toHaveBeenCalled();
  });

  it('Delete → Confirm calls deleteInstance(id) and fires onDeleted', async () => {
    vi.mocked(commands.deleteInstance).mockClear();
    const onDeleted = vi.fn();
    const { getByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ id: 'doomed' }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted,
      },
    });
    await fireEvent.click(getByTestId('imported-detail-delete'));
    await fireEvent.click(getByTestId('imported-detail-delete-confirm'));
    await waitFor(() => {
      expect(commands.deleteInstance).toHaveBeenCalledWith('doomed');
      expect(onDeleted).toHaveBeenCalled();
    });
  });

  // Bundle 2 — provenance badges + restore + name enrichment.

  it('recovers display name via the batched modsProjects lookup', async () => {
    vi.mocked(commands.modsProjects).mockResolvedValueOnce({
      status: 'ok',
      data: [
        {
          source: 'modrinth',
          project_id: 'p1',
          slug: 'xaeros-minimap',
          name: "Xaero's Minimap",
          summary: '',
          icon_url: null,
          downloads: 0,
          author: '',
          updated_at: null,
        },
      ],
    });
    vi.mocked(commands.modsListInstalled).mockResolvedValueOnce({
      status: 'ok',
      data: [
        {
          filename: 'minimap.jar',
          sha1: 'a',
          name: '25.3.14', // raw version-number-like display
          version_number: '25.3.14',
          source: 'modrinth',
          project_id: 'p1',
          version_id: 'v1',
          installed_at: '',
          enabled: true,
        },
      ],
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const list = await findByTestId('imported-detail-mods-list');
    await waitFor(() => {
      expect(list.textContent).toContain("Xaero's Minimap");
    });
  });

  it("renders 'from pack' badge for mods present in the origin", async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Cool Pack',
          version: '1.0',
          files: [
            {
              sha1: 'a',
              name: 'Sodium',
              filename: 'sodium.jar',
              install_path: 'mods/sodium.jar',
              url: 'https://cdn',
              size: 1,
              project_id: 'p1',
              version_id: 'v1',
              env_client: 'required',
              source: 'modrinth',
            },
          ],
        },
        installed_shas: ['a'],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const badge = await findByTestId('mod-badge-pack-a');
    expect(badge.textContent).toContain('pack');
  });

  it("renders 'user-installed' badge for mods with a source but not in origin", async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Cool Pack',
          version: '1.0',
          files: [],
        },
        installed_shas: ['a', 'b'],
        removed_files: [],
        added_count: 2,
        is_modified: true,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    // mod 'a' has source 'modrinth' set in the default list mock
    const badge = await findByTestId('mod-badge-user-a');
    expect(badge.textContent).toContain('+');
  });

  it("renders 'manual' badge for mods without a source", async () => {
    vi.mocked(commands.modsListInstalled).mockResolvedValueOnce({
      status: 'ok',
      data: [
        {
          filename: 'manual.jar',
          sha1: 'm',
          name: 'manual.jar',
          version_number: null,
          source: null,
          project_id: null,
          version_id: null,
          installed_at: '',
          enabled: true,
        },
      ],
    });
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Cool Pack',
          version: '1.0',
          files: [],
        },
        installed_shas: ['m'],
        removed_files: [],
        added_count: 1,
        is_modified: true,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const badge = await findByTestId('mod-badge-manual-m');
    expect(badge.textContent).toContain('?');
  });

  it('renders Removed-from-pack section when status.removed_files is non-empty', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Cool Pack',
          version: '1.0',
          files: [
            {
              sha1: 'gone',
              name: 'Removed Mod',
              filename: 'removed.jar',
              install_path: 'mods/removed.jar',
              url: 'https://cdn',
              size: 1,
              project_id: 'pr',
              version_id: 'vr',
              env_client: 'required',
              source: 'modrinth',
            },
          ],
        },
        installed_shas: [],
        removed_files: [
          {
            sha1: 'gone',
            name: 'Removed Mod',
            filename: 'removed.jar',
            install_path: 'mods/removed.jar',
            url: 'https://cdn',
            size: 1,
            project_id: 'pr',
            version_id: 'vr',
            env_client: 'required',
            source: 'modrinth',
          },
        ],
        added_count: 0,
        is_modified: true,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const section = await findByTestId('imported-detail-removed-section');
    expect(section.textContent).toContain('Removed Mod');
  });

  it('lists missing mods with three states, reason chips, source links, and correct header count', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Cool Pack',
          version: '1.0',
          files: [],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [
          {
            entry: {
              reason: 'distribution_disabled',
              mod_name: 'SRP',
              manual_action_url: 'https://www.curseforge.com/projects/1',
              filename: 'srp.jar',
              size: 1,
              sha1: 'aa',
              project_id: '1',
              meta: {
                file_id: null,
                md5: null,
                install_path: null,
                required: true,
                download_url: null,
              },
            },
            state: 'missing',
          },
          {
            entry: {
              reason: 'distribution_disabled',
              mod_name: 'JEI',
              manual_action_url: 'https://www.curseforge.com/projects/2',
              filename: 'jei.jar',
              size: 2,
              sha1: 'bb',
              project_id: '2',
              meta: {
                file_id: null,
                md5: null,
                install_path: null,
                required: true,
                download_url: null,
              },
            },
            state: 'different_version',
          },
          {
            entry: {
              reason: 'host_not_allowed',
              mod_name: 'Lib',
              manual_action_url: 'https://example.com/lib.jar',
              filename: 'lib.jar',
              size: 3,
              sha1: 'cc',
              project_id: null,
              meta: {
                file_id: null,
                md5: null,
                install_path: null,
                required: true,
                download_url: null,
              },
            },
            state: 'installed',
          },
        ],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const section = await findByTestId('imported-detail-missing-section');

    // All three entries are rendered.
    expect(section.textContent).toContain('SRP');
    expect(section.textContent).toContain('JEI');
    expect(section.textContent).toContain('Lib');

    // The missing entry shows the reason chip.
    expect(section.textContent).toContain("Its author doesn't let other launchers download it");

    // The different_version entry shows the version note.
    expect(section.textContent).toMatch(/different version/i);

    // Header count is 2 (missing + different_version, not the installed one).
    expect(section.textContent).toContain('(2)');

    // The "Open ↗" controls are now <button>s routing through the Tauri opener
    // plugin — not <a href> — to prevent javascript: injection.
    const links = within(section).getAllByText('Mod page') as HTMLButtonElement[];
    expect(links[0].tagName).toBe('BUTTON');
    expect(links[0].getAttribute('href')).toBeNull();
    // Clicking each button must invoke openUrl with the correct manual_action_url.
    // links[0] = SRP (state: missing), links[1] = JEI (state: different_version).
    // Lib (state: installed) has no Open ↗ button.
    openUrlMock.mockClear();
    await fireEvent.click(links[0]);
    await vi.waitFor(() => {
      expect(openUrlMock).toHaveBeenCalledWith('https://www.curseforge.com/projects/1');
    });
    openUrlMock.mockClear();
    await fireEvent.click(links[1]);
    await vi.waitFor(() => {
      expect(openUrlMock).toHaveBeenCalledWith('https://www.curseforge.com/projects/2');
    });
  });

  it('refuses to open a non-https manual_action_url from a crafted pack', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Evil Pack',
          version: '1.0',
          files: [],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [
          {
            entry: {
              reason: 'host_not_allowed',
              mod_name: 'Evil',
              manual_action_url: 'file:///C:/Windows/System32/calc.exe',
              filename: 'evil.jar',
              size: 1,
              sha1: 'ee',
              project_id: null,
              meta: {
                file_id: null,
                md5: null,
                install_path: null,
                required: true,
                download_url: null,
              },
            },
            state: 'missing',
          },
        ],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const section = await findByTestId('imported-detail-missing-section');
    openUrlMock.mockClear();
    await fireEvent.click(within(section).getByText('Open link'));
    await new Promise((r) => setTimeout(r, 20));
    expect(openUrlMock).not.toHaveBeenCalled();
  });

  it('opens Finish install from the missing-files section', async () => {
    const { manualDownloads } = await import('$lib/modpacks/manual/manual-downloads.svelte');
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'curseforge',
          project_name: 'Cool Pack',
          version: '1.0',
          files: [],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [
          {
            entry: {
              reason: 'distribution_disabled',
              mod_name: 'SRP',
              manual_action_url: 'https://www.curseforge.com/projects/1',
              filename: 'srp.jar',
              size: 1,
              sha1: 'aa',
              project_id: '1',
              meta: {
                file_id: '5',
                md5: null,
                install_path: null,
                required: true,
                download_url: null,
              },
            },
            state: 'missing',
          },
        ],
      },
    } as never);
    const inst = instance();
    const { findByRole } = render(ImportedDetailDrawer, {
      props: { inst, onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    await fireEvent.click(await findByRole('button', { name: /finish install/i }));
    expect(manualDownloads.instanceId).toBe(inst.id);
  });

  it('lists skipped oversized overrides as an informational section', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'All Of Create',
          version: '1.0.7',
          files: [],
          missing_mods: [],
          // 261361205 bytes = 249 MB — the real "mods.rar bundled in
          // overrides/mods/" case that used to abort the whole import.
          skipped_overrides: [{ path: 'mods/mods.rar', size: 261361205 }],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const section = await findByTestId('imported-detail-skipped-section');
    expect(section.textContent).toContain('mods/mods.rar');
    expect(section.textContent).toContain('249.3 MB');
    // Heading count reflects the one skipped file.
    expect(section.textContent).toContain('(1)');
  });

  it('says why each skipped file was left out: too large, or shared by settings sync', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'All Of Create',
          version: '1.0.7',
          files: [],
          missing_mods: [],
          skipped_overrides: [
            { path: 'mods/mods.rar', size: 261361205, reason: 'size' },
            { path: 'servers.dat', size: 120, reason: 'synced' },
          ],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const section = await findByTestId('imported-detail-skipped-section');
    expect(section.textContent).toContain('(2)');
    expect(section.textContent).toContain('exceed the size limit');
    const synced = within(section).getByTestId('imported-detail-skipped-synced');
    expect(synced.textContent).toContain('shares these files with your other instances');
    // The synced row is listed under its own explanation, not the size one.
    const list = synced.nextElementSibling as HTMLElement;
    expect(list.textContent).toContain('servers.dat');
    expect(list.textContent).not.toContain('mods/mods.rar');
  });

  it('shows only the size explanation for rows saved before reasons existed', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'All Of Create',
          version: '1.0.7',
          files: [],
          missing_mods: [],
          skipped_overrides: [{ path: 'mods/mods.rar', size: 261361205 }],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const section = await findByTestId('imported-detail-skipped-section');
    expect(section.textContent).toContain('exceed the size limit');
    expect(within(section).queryByTestId('imported-detail-skipped-synced')).toBeNull();
  });

  /// A pack that could not bundle every file ships a completer mod that fetches
  /// the rest on first launch. The drawer is where the user finds out WHICH
  /// files those are — the same surface that already explains what the import
  /// skipped and what it could not resolve, rather than a fifth place to look.
  it('lists what the pack is still waiting for, with a link per row', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Better MC',
          version: 'v40',
          files: [],
          missing_mods: [],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
        pack_completion: {
          total: 2,
          outstanding: [
            {
              display_name: 'Balm (Fabric Edition)',
              pattern: 'balm-fabric-1.20.1-7.3.38.jar',
              url: 'https://example.invalid/balm',
              destination: 'mods',
            },
            // No url: the pack author left one out. The row must still render.
            {
              display_name: 'Stay Clear',
              pattern: 'Stay Clear V1.1 [1.20.1].zip',
              url: null,
              destination: 'resourcepacks',
            },
          ],
        },
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });

    const section = await findByTestId('imported-detail-pending-section');
    const rows = section.querySelectorAll('[data-testid="pending-file-row"]');
    expect(rows).toHaveLength(2);
    expect(section.textContent).toContain('Balm (Fabric Edition)');
    expect(section.textContent).toContain('Stay Clear');
    expect(section.textContent).toContain('resourcepacks');

    // The row without a url renders no open control rather than disappearing.
    const opens = section.querySelectorAll('[data-testid="pending-file-open"]');
    expect(opens).toHaveLength(1);

    // The URL comes from a third-party file inside the instance: it is opened
    // only by this click, never automatically.
    expect(openUrlMock).not.toHaveBeenCalledWith('https://example.invalid/balm');
    await fireEvent.click(opens[0]);
    await vi.waitFor(() => {
      expect(openUrlMock).toHaveBeenCalledWith('https://example.invalid/balm');
    });
  });

  it('refuses to open a non-https pending-file url from a crafted completion manifest', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Better MC',
          version: 'v40',
          files: [],
          missing_mods: [],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
        pack_completion: {
          total: 1,
          outstanding: [
            {
              display_name: 'Balm (Fabric Edition)',
              pattern: 'balm-fabric-1.20.1-7.3.38.jar',
              // Verbatim from the third-party missing_mods_checker.json inside
              // the instance — the scheme is attacker-controlled.
              url: 'javascript:alert(1)',
              destination: 'mods',
            },
          ],
        },
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const section = await findByTestId('imported-detail-pending-section');
    openUrlMock.mockClear();
    await fireEvent.click(section.querySelector('[data-testid="pending-file-open"]')!);
    await new Promise((r) => setTimeout(r, 20));
    expect(openUrlMock).not.toHaveBeenCalled();
  });

  it('renders inert wrong-loader jars as an informational section', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Some Forge Pack',
          version: '1.0',
          files: [],
          missing_mods: [],
          skipped_overrides: [],
          // A Fabric-only jar bundled in a Forge instance — inert.
          inert_loader_jars: [{ filename: 'fabric-only-mod.jar', detected_loader: 'Fabric' }],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const section = await findByTestId('imported-detail-inert-section');
    expect(section.textContent).toContain('fabric-only-mod.jar');
    expect(section.textContent).toContain('Fabric');
    // Heading count reflects the one inert jar.
    expect(section.textContent).toContain('(1)');
  });

  it('omits the inert section when inert_loader_jars is empty', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Clean Pack',
          version: '1.0',
          files: [],
          missing_mods: [],
          skipped_overrides: [],
          inert_loader_jars: [],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { queryByTestId, findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    // Wait for the status fetch to settle (mods list resolves), then assert absence.
    await findByTestId('imported-detail-mods-list');
    expect(queryByTestId('imported-detail-inert-section')).toBeNull();
  });

  it('a set from a friend names them, and never advises importing it again', async () => {
    const bundled = {
      sha1: 'b1',
      name: 'Own mod',
      filename: 'own.jar',
      install_path: 'mods/own.jar',
      url: '',
      size: 1,
      project_id: '',
      version_id: '',
      env_client: 'required' as const,
      source: 'modrinth' as const,
    };
    const status = {
      status: 'ok' as const,
      data: {
        origin: {
          project_id: null,
          source: 'modrinth' as const,
          project_name: 'Set',
          version: '2',
          files: [bundled],
          missing_mods: [],
          skipped_overrides: [],
        },
        installed_shas: [],
        removed_files: [bundled],
        added_count: 0,
        is_modified: true,
        missing_mods: [],
      },
    };
    const open = (over: object) =>
      render(ImportedDetailDrawer, {
        props: {
          inst: { ...instance(), mrpack_source: null, mrpack_project_id: null, ...over },
          onClose: () => {},
          onOpenInstance: () => {},
          onDeleted: () => {},
        },
      });
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce(status);
    const theirs = open({ from_friend: true });
    await theirs.findByTestId('imported-detail-removed-section');
    expect(theirs.container.ownerDocument.body.textContent).toContain('From a friend');
    expect(theirs.queryByTestId('imported-detail-reimport')).toBeNull();
    theirs.unmount();

    vi.mocked(commands.modpackStatus).mockResolvedValueOnce(status);
    const file = open({});
    await file.findByTestId('imported-detail-reimport');
    expect(file.container.ownerDocument.body.textContent).not.toContain('From a friend');
  });

  it('does not count a .zip.txt under shaderpacks/ as a shaderpack', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'All Of Create',
          version: '1.0.7',
          files: [
            {
              sha1: 's1',
              name: 'Complementary r5.7.1',
              filename: 'Complementary_r5.7.1.zip',
              install_path: 'shaderpacks/Complementary_r5.7.1.zip',
              url: '',
              size: 1000,
              project_id: '',
              version_id: '',
              env_client: 'required',
              source: 'modrinth',
            },
            {
              sha1: 's2',
              name: 'Complementary r5.6.1 note',
              filename: 'Complementary_r5.6.1.zip.txt',
              install_path: 'shaderpacks/Complementary_r5.6.1.zip.txt',
              url: '',
              size: 50,
              project_id: '',
              version_id: '',
              env_client: 'required',
              source: 'modrinth',
            },
          ],
          missing_mods: [],
          skipped_overrides: [],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const shaders = await findByTestId('imported-detail-shaderpacks');
    // The real shaderpack (.zip) still renders — rows show the display name.
    expect(shaders.textContent).toContain('Complementary r5.7.1');
    // The .zip.txt download note is reclassified out of the shaderpacks list.
    expect(shaders.textContent).not.toContain('note');
    expect(shaders.textContent).not.toContain('.zip.txt');

    // The reclassified .zip.txt file lands in the Configs section instead.
    // Configs is a collapsed-by-default <details> — expand to read its body.
    const configsSection = (await findByTestId(
      'imported-detail-configs-section',
    )) as HTMLDetailsElement;
    configsSection.open = true;
    await tick();
    const configs = await findByTestId('imported-detail-configs');
    // Configs rows render the install_path.
    expect(configs.textContent).toContain('Complementary_r5.6.1.zip.txt');
  });

  it('opens attention sections and collapses inventory by default, attention first', async () => {
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'P',
          version: '1',
          files: [
            {
              sha1: 'r',
              name: 'RP',
              filename: 'RP.zip',
              install_path: 'resourcepacks/RP.zip',
              url: '',
              size: 1000,
              project_id: '',
              version_id: '',
              env_client: 'required',
              source: 'modrinth',
            },
          ],
          missing_mods: [],
          skipped_overrides: [{ path: 'mods/mods.rar', size: 261361205 }],
        },
        installed_shas: [],
        removed_files: [],
        added_count: 0,
        is_modified: false,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
    const skipped = (await findByTestId('imported-detail-skipped-section')) as HTMLDetailsElement;
    const rp = (await findByTestId('imported-detail-resourcepacks-section')) as HTMLDetailsElement;
    // Attention open, inventory collapsed.
    expect(skipped.open).toBe(true);
    expect(rp.open).toBe(false);
    // Attention renders before inventory in document order.
    expect(skipped.compareDocumentPosition(rp) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // Asset size is shown (expand to read the collapsed body).
    rp.open = true;
    await tick();
    expect((await findByTestId('imported-detail-resourcepacks')).textContent).toMatch(
      /\d+\s?(B|KB|MB)/,
    );
  });

  afterEach(async () => {
    const { drawerCache } = await import('$lib/modpacks/drawer-cache');
    drawerCache.clear();
  });

  it('renders cached mods immediately on reopen, with no Loading state', async () => {
    const { drawerCache } = await import('$lib/modpacks/drawer-cache');
    drawerCache.set('i1', {
      mods: [
        {
          filename: 'cached.jar',
          sha1: 'c1',
          name: 'Cached Mod',
          version_number: null,
          source: null,
          project_id: null,
          version_id: null,
          installed_at: '',
          enabled: true,
        },
      ],
      status: null,
      nameMap: new Map(),
    });
    const { getByTestId, queryByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ id: 'i1' }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    // Seeded synchronously from the cache — no "Loading…" placeholder.
    expect(queryByTestId('imported-detail-mods-loading')).toBeNull();
    expect(getByTestId('imported-detail-mods-list').textContent).toContain('Cached Mod');
  });

  it('Restore button calls modpackRestoreFile with the right sha', async () => {
    vi.mocked(commands.modpackRestoreFile).mockClear();
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce({
      status: 'ok',
      data: {
        origin: {
          project_id: null,
          source: 'modrinth',
          project_name: 'Cool Pack',
          version: '1.0',
          files: [
            {
              sha1: 'gone-sha',
              name: 'Gone',
              filename: 'gone.jar',
              install_path: 'mods/gone.jar',
              url: 'https://cdn',
              size: 1,
              project_id: 'pg',
              version_id: 'vg',
              env_client: 'required',
              source: 'modrinth',
            },
          ],
        },
        installed_shas: [],
        removed_files: [
          {
            sha1: 'gone-sha',
            name: 'Gone',
            filename: 'gone.jar',
            install_path: 'mods/gone.jar',
            url: 'https://cdn',
            size: 1,
            project_id: 'pg',
            version_id: 'vg',
            env_client: 'required',
            source: 'modrinth',
          },
        ],
        added_count: 0,
        is_modified: true,
        missing_mods: [],
      },
    });
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance({ id: 'inst-x' }),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const btn = await findByTestId('imported-detail-restore-gone-sha');
    await fireEvent.click(btn);
    await waitFor(() => {
      expect(commands.modpackRestoreFile).toHaveBeenCalledWith('inst-x', 'gone-sha');
    });
  });
});

// ── inert-jar section: one-click Disable (FCAP C3) ────────────────────────
describe('inert-jar disable action', () => {
  const inertStatus = (files: PackOriginFile[] = []) => ({
    status: 'ok' as const,
    data: {
      origin: {
        project_id: null,
        source: 'modrinth' as ModSource,
        project_name: 'Cool Pack',
        version: '1.0',
        files,
        inert_loader_jars: [{ filename: 'wrong.jar', detected_loader: 'Fabric' }],
      },
      installed_shas: [],
      removed_files: [],
      added_count: 0,
      is_modified: false,
      missing_mods: [],
    },
  });
  const wrongJarRow = (enabled: boolean) => ({
    filename: 'wrong.jar',
    sha1: 'ws',
    name: 'Wrong Loader Mod',
    version_number: '1.0',
    source: null,
    project_id: null,
    version_id: null,
    installed_at: '',
    enabled,
  });

  it('offers Disable on an enabled inert jar and calls modsDisable with its sha', async () => {
    vi.mocked(commands.modsListInstalled).mockResolvedValueOnce({
      status: 'ok',
      data: [wrongJarRow(true)],
    });
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce(inertStatus());
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const section = await findByTestId('imported-detail-inert-section');
    const btn = within(section).getByRole('button', { name: 'Disable' });
    await fireEvent.click(btn);
    await waitFor(() => {
      expect(commands.modsDisable).toHaveBeenCalledWith('i1', 'ws');
    });
    // Through the guarded path: what depends on the jar is asked before it goes off.
    expect(commands.modsRemovalImpact).toHaveBeenCalledWith('i1', ['ws']);
  });

  it('shows a disabled note instead of the button when the jar is already disabled', async () => {
    vi.mocked(commands.modsListInstalled).mockResolvedValueOnce({
      status: 'ok',
      data: [wrongJarRow(false)],
    });
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce(inertStatus());
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const section = await findByTestId('imported-detail-inert-section');
    expect(within(section).queryByRole('button', { name: 'Disable' })).toBeNull();
    expect(within(section).getByText('disabled')).toBeTruthy();
  });

  it('renders neither button nor note when no installed mod matches the filename', async () => {
    vi.mocked(commands.modsListInstalled).mockResolvedValueOnce({ status: 'ok', data: [] });
    vi.mocked(commands.modpackStatus).mockResolvedValueOnce(inertStatus());
    const { findByTestId } = render(ImportedDetailDrawer, {
      props: {
        inst: instance(),
        onClose: () => {},
        onOpenInstance: () => {},
        onDeleted: () => {},
      },
    });
    const section = await findByTestId('imported-detail-inert-section');
    expect(within(section).queryByRole('button', { name: 'Disable' })).toBeNull();
    expect(within(section).queryByText('disabled')).toBeNull();
  });
});

// ── update banner: what runs and what only waits ─────────────────────────
describe('pack update in progress', () => {
  const V2 = {
    id: 'ver-2',
    name: '2.0',
    version_number: '2.0.0',
    game_versions: ['1.20.1'],
    loaders: ['fabric'],
    date_published: '2026-01-01T00:00:00Z',
  };
  const renderWithUpdate = () => {
    vi.mocked(commands.modpackUpdateStatus).mockResolvedValueOnce({
      status: 'ok',
      data: { kind: 'update_available', entry: V2 },
    });
    return render(ImportedDetailDrawer, {
      props: { inst: instance(), onClose: () => {}, onOpenInstance: () => {}, onDeleted: () => {} },
    });
  };

  // Nothing runs while the update's confirm dialog waits for a yes. The drawer
  // used to show its updating line from the first click on, so behind the open
  // dialog it said an update was running.
  it('does not claim an update is running while its confirm dialog waits', async () => {
    const { findByTestId, queryByTestId } = renderWithUpdate();
    await fireEvent.click(await findByTestId('imported-detail-update-button'));
    await findByTestId('update-confirm');
    expect(queryByTestId('imported-detail-updating')).toBeNull();
  });

  it('shows the update as running while the new version is fetched', async () => {
    let land!: (v: { status: 'ok'; data: string }) => void;
    vi.mocked(commands.modpackFetchToTemp).mockReturnValueOnce(
      new Promise((r) => {
        land = r;
      }),
    );
    const { findByTestId, queryByTestId } = renderWithUpdate();
    await fireEvent.click(await findByTestId('imported-detail-update-button'));
    const whileFetching = queryByTestId('imported-detail-updating') !== null;
    land({ status: 'ok', data: '/tmp/pack.mrpack' });
    await findByTestId('update-confirm');
    expect(whileFetching).toBe(true);
  });
});
