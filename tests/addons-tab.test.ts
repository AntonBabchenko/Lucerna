// AddonsTab behaviour: the content-kind switch (Mods · Resource packs ·
// Shaders · Data packs) with the active kind's (i) explainer at its end, and
// how the mod-only chrome (the .jar dropzone) and the shader hint banner
// appear/disappear by kind.
//
// The tab pulls in ModBrowseView (fires IPC on mount), InstalledModsView,
// and InstalledAssetsView. We mock the whole bindings layer so the tab
// renders against empty results and no real Tauri calls happen.

import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    // ModBrowseView (Browse branch) on mount
    modsGetCurseforgeKeyStatus: vi.fn().mockResolvedValue({ status: 'ok', data: 'set' }),
    modsSearch: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: { hits: [], total: 0, offset: 0, page_size: 20 } }),
    modsListInstalled: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    // ModDetailModal (opened by the Iris deep-link) loads a project + versions.
    modsProjects: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    modsProject: vi.fn().mockResolvedValue({
      status: 'ok',
      data: {
        summary: {
          source: 'modrinth',
          project_id: 'YL57xq9U',
          slug: 'iris',
          name: 'Iris Shaders',
          summary: 'A modern shaders mod for Minecraft.',
          icon_url: null,
          downloads: 0,
          author: 'coderbot',
          updated_at: null,
        },
        body_html: null,
        gallery: [],
      },
    }),
    modsVersions: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    // The Shaders hint asks, on a vanilla profile, whether each mod loader is installable.
    listFabricLoaders: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: [{ version: '1', stable: true, build: 1 }] }),
    listNeoforgeLoaders: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: [{ version: '1', stable: true, build: 1 }] }),
    listForgeLoaders: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: [{ version: '1', stable: true, build: 1 }] }),
    modsPackOriginSummary: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    modsDependencyGraph: vi.fn().mockResolvedValue({ status: 'ok', data: { roots: [] } }),
    instanceDependencyPreflight: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: { violations: [] } }),
    scanInstanceModCompat: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    checkInstanceModCompat: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    modsInspectLocal: vi.fn().mockResolvedValue({
      status: 'ok',
      data: {
        loader_mismatch: false,
        platform_mismatch: false,
        platform_axis: null,
        platform_declared: null,
        detected_loader: null,
      },
    }),
    modsInstallLocal: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    // InstalledAssetsView (rp/shader installed list)
    assetsList: vi.fn().mockResolvedValue({ status: 'ok', data: { files: [], folders: [] } }),
    assetsCheckUpdates: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    assetInstall: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    assetUninstall: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    // Datapack kind: the 1.13+ gate + the library listing (Browse badges and
    // the Installed-datapacks view read the same command).
    instanceSupportsDatapacks: vi.fn().mockResolvedValue({ status: 'ok', data: true }),
    datapacksListLibrary: vi.fn().mockResolvedValue({
      status: 'ok',
      data: { entries: [], worlds: [] },
    }),
    datapacksCheckUpdates: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    datapacksInstallFromFile: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    listWorldNames: vi.fn().mockResolvedValue({ status: 'ok', data: [] }),
    // InstalledDatapacksView (Data packs → Installed) reads the running state: it gates its
    // writes on the running game.
    runningInstances: vi.fn().mockResolvedValue([]),
  },
  events: {
    modInstalled: { listen: () => Promise.resolve(() => {}) },
    modUninstalled: { listen: () => Promise.resolve(() => {}) },
    modToggle: { listen: () => Promise.resolve(() => {}) },
    modsReconciled: { listen: () => Promise.resolve(() => {}) },
    gpuPrefApplied: { listen: () => Promise.resolve(() => {}) },
    processSpawned: { listen: () => Promise.resolve(() => {}) },
    processExited: { listen: () => Promise.resolve(() => {}) },
  },
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn().mockResolvedValue([]) }));
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: vi.fn().mockResolvedValue(undefined) }));

import { commands } from '$lib/ipc/bindings';
import AddonsTab from '$lib/mods/AddonsTab.svelte';
import { resetAddonsViewMemory } from '$lib/mods/addons-view-memory.svelte';
import { __resetShaderLoaderAvailabilityCache } from '$lib/mods/shader-loader-availability';
import { markSeen } from '$lib/onboarding/contextual-tours';
import { modBrowserNav } from '$lib/settings/state.svelte';

beforeEach(() => markSeen('addons'));

const props = {
  instanceId: 'i',
  instanceName: 'Test',
  mcVersion: '1.20.1',
  loader: 'fabric' as const,
};

const IRIS = 'YL57xq9U';
const OCULUS = 'GchcoXML';

// A full ModVersion: the Iris/Oculus deep-link feeds the same mock into the detail modal.
const modVersion = (projectId: string, loader: string, mc: string) => ({
  source: 'modrinth',
  project_id: projectId,
  version_id: `${projectId}-${loader}-${mc}`,
  name: 'v',
  version_number: '1.0.0',
  mc_versions: [mc],
  loaders: [loader],
  primary_file: {
    filename: `${projectId}.jar`,
    url: '',
    sha1: '',
    size: 0,
    distribution_allowed: true,
  },
  deps: [],
  published_at: null,
});

/** `modsVersions` answering "has a version" for the listed `project:loader` pairs. */
const versionsFor =
  (...pairs: string[]) =>
  async (_source: string, id: string, mc: string | null, loader: string | null) => ({
    status: 'ok' as const,
    data: pairs.includes(`${id}:${loader}`) ? [modVersion(id, loader ?? '', mc ?? '')] : [],
  });

// The strip's overlay is positioned against its nearest `relative` ancestor: that must be the
// host's content box, i.e. contain the list / catalog area under the strip.
const overlayHost = () => {
  let el = screen.getByTestId('file-dropzone-overlay').parentElement;
  while (el && !el.classList.contains('relative')) el = el.parentElement;
  return el;
};

describe('AddonsTab', () => {
  afterEach(async () => {
    const { droppedMods, modBrowseOpenProject } = await import('$lib/settings/state.svelte');
    droppedMods.value = null;
    modBrowseOpenProject.value = null;
    // The sub-view is remembered per kind for the session (module state): each case starts fresh.
    resetAddonsViewMemory();
    // The shader hint remembers answers for the session; clearAllMocks keeps implementations.
    __resetShaderLoaderAvailabilityCache();
    vi.mocked(commands.modsVersions).mockResolvedValue({ status: 'ok', data: [] });
    // Reset all mock call counts between tests so assertions about "not called"
    // are not poisoned by invocations from earlier tests.
    vi.clearAllMocks();
  });

  it('rainbow-animates the Shaders tab icon (only) when the effect is enabled', async () => {
    const { rainbowFx } = await import('$lib/fx/rainbow-fx.svelte');
    rainbowFx.set(true);
    render(AddonsTab, { props });
    const shaderSvg = screen.getByRole('tab', { name: 'Shaders' }).querySelector('svg');
    expect(shaderSvg?.classList.contains('icon-rainbow-hover')).toBe(true);
    // The other kind tabs must NOT carry the effect.
    const modSvg = screen.getByRole('tab', { name: 'Mods' }).querySelector('svg');
    expect(modSvg?.classList.contains('icon-rainbow-hover')).toBe(false);
  });

  it('does not animate the Shaders tab icon when the effect is disabled', async () => {
    const { rainbowFx } = await import('$lib/fx/rainbow-fx.svelte');
    rainbowFx.set(false);
    render(AddonsTab, { props });
    const shaderSvg = screen.getByRole('tab', { name: 'Shaders' }).querySelector('svg');
    expect(shaderSvg?.classList.contains('icon-rainbow-hover')).toBe(false);
    rainbowFx.set(true); // restore default-on for other suites
  });

  it('renders the content-kind switch with the four labels and the mod dropzone by default', () => {
    render(AddonsTab, { props });
    expect(screen.getByRole('tab', { name: 'Mods' })).toBeTruthy();
    expect(screen.getByRole('tab', { name: 'Resource packs' })).toBeTruthy();
    expect(screen.getByRole('tab', { name: 'Shaders' })).toBeTruthy();
    // The 1.13+ gate starts optimistic, so the fourth tab is there on first render.
    expect(screen.getByRole('tab', { name: 'Data packs (Beta)' })).toBeTruthy();
    // Default kind is 'mod' → the .jar dropzone affordance is present.
    expect(screen.getByTestId('file-dropzone')).toBeTruthy();
    // Mods radio is selected by default.
    expect(screen.getByRole('tab', { name: 'Mods' }).getAttribute('aria-selected')).toBe('true');
  });

  it('on Fabric shows only Iris (no OptiFine, no Oculus) plus the shader dropzone', async () => {
    vi.mocked(commands.modsVersions).mockImplementation(versionsFor(`${IRIS}:fabric`) as never);
    render(AddonsTab, { props }); // props.loader === 'fabric'
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Iris' })).toBeTruthy();
    });
    expect(screen.queryByRole('button', { name: /OptiFine/ })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Oculus' })).toBeNull();
    expect(screen.getByTestId('file-dropzone')).toBeTruthy();
  });

  it('on vanilla names the mod loaders that would work instead of offering OptiFine', async () => {
    const { instanceSettingsNav } = await import(
      '$lib/instances/settings/instance-settings-nav.svelte'
    );
    vi.mocked(commands.modsVersions).mockImplementation(versionsFor(`${IRIS}:fabric`) as never);
    render(AddonsTab, { props: { ...props, loader: 'vanilla' } });
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    expect(await screen.findByText('Fabric: Iris')).toBeTruthy();
    // 1.20.1 has a released Forge OptiFine; Oculus has no version here in this mock.
    expect(screen.getByText('Forge: OptiFine')).toBeTruthy();
    expect(screen.queryByRole('button', { name: /OptiFine/ })).toBeNull();
    try {
      await fireEvent.click(screen.getByRole('button', { name: 'Choose a mod loader' }));
      // Asks for this profile's Settings tab at the loader field.
      expect(instanceSettingsNav.value).toEqual({ instanceId: 'i', field: 'loader' });
    } finally {
      instanceSettingsNav.value = null;
    }
  });

  it('with no profile explains the shader loaders without offering any', async () => {
    render(AddonsTab, { props: { ...props, instanceId: null, mcVersion: null, loader: null } });
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    expect(await screen.findByText(/Once you select a profile/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Iris' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Oculus' })).toBeNull();
    expect(screen.queryByRole('button', { name: /OptiFine/ })).toBeNull();
  });

  it('clicking Iris jumps to the Mods segment and opens the Iris detail modal', async () => {
    vi.mocked(commands.modsVersions).mockImplementation(versionsFor(`${IRIS}:fabric`) as never);
    render(AddonsTab, { props });
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    const iris = await screen.findByRole('button', { name: 'Iris' });
    await fireEvent.click(iris);

    // Mods segment becomes active (kind flipped to 'mod').
    await waitFor(() => {
      expect(screen.getByRole('tab', { name: 'Mods' }).getAttribute('aria-selected')).toBe('true');
    });
    // The detail modal opened against the Iris project.
    expect(await screen.findByRole('dialog')).toBeTruthy();
    expect(await screen.findByText('Iris Shaders')).toBeTruthy();
  });

  it('a search asked for from elsewhere opens the mod catalogue with it, whatever kind was open', async () => {
    render(AddonsTab, { props });
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    modBrowserNav.value = { view: 'browse', query: 'superb_steeds' };
    await waitFor(() =>
      expect(JSON.stringify(vi.mocked(commands.modsSearch).mock.lastCall)).toContain(
        'superb_steeds',
      ),
    );
    expect(modBrowserNav.value).toBeNull();
    expect(screen.getByRole('tab', { name: 'Mods' }).getAttribute('aria-selected')).toBe('true');
  });

  it('clicking OptiFine opens the optifine.net downloads page externally', async () => {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    render(AddonsTab, { props: { ...props, loader: 'forge' } }); // 1.20.1: a released Forge OptiFine
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    const optifine = await screen.findByRole('button', { name: /OptiFine/ });
    await fireEvent.click(optifine);
    await waitFor(() => {
      expect(openUrl).toHaveBeenCalledWith('https://optifine.net/downloads');
    });
  });

  it('shows no hint banner but shows the resource-pack dropzone when Resource packs is selected', async () => {
    render(AddonsTab, { props });
    await fireEvent.click(screen.getByRole('tab', { name: 'Resource packs' }));
    await waitFor(() => {
      expect(
        screen.getByRole('tab', { name: 'Resource packs' }).getAttribute('aria-selected'),
      ).toBe('true');
    });
    expect(screen.queryByRole('button', { name: 'Iris' })).toBeNull();
    expect(screen.getByTestId('file-dropzone')).toBeTruthy();
  });

  it('switching to a kind never visited lands on Browse', async () => {
    render(AddonsTab, { props });

    // Open the Installed sub-tab while on Mods.
    await fireEvent.click(screen.getByRole('tab', { name: 'Installed' }));
    await waitFor(() => {
      expect(screen.getByRole('tab', { name: 'Installed' }).getAttribute('aria-selected')).toBe(
        'true',
      );
    });

    // Switch to Shaders — a kind with no remembered view starts on Browse.
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    await waitFor(() => {
      expect(screen.getByRole('tab', { name: 'Browse' }).getAttribute('aria-selected')).toBe(
        'true',
      );
    });
    expect(screen.getByRole('tab', { name: 'Installed' }).getAttribute('aria-selected')).toBe(
      'false',
    );

    // InstalledAssetsView must NOT be mounted — installedMounted was reset to
    // false by the kind switch. We assert on its unique "Check for updates"
    // button rather than assetsList: the Browse pane (ModBrowseView) now also
    // calls assetsList on mount for non-mod kinds to drive installed-state
    // badges, so that command is no longer a mount signal for the Installed view.
    expect(screen.queryByRole('button', { name: 'Check for updates' })).toBeNull();
  });

  it('remembers Browse / Installed per kind, across kind switches and remounts', async () => {
    const { unmount } = render(AddonsTab, { props });
    await fireEvent.click(screen.getByRole('tab', { name: 'Installed' }));
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    expect(screen.getByRole('tab', { name: 'Browse' }).getAttribute('aria-selected')).toBe('true');
    await fireEvent.click(screen.getByRole('tab', { name: 'Mods' }));
    expect(screen.getByRole('tab', { name: 'Installed' }).getAttribute('aria-selected')).toBe(
      'true',
    );
    unmount();
    render(AddonsTab, { props });
    expect(screen.getByRole('tab', { name: 'Installed' }).getAttribute('aria-selected')).toBe(
      'true',
    );
  });

  it('a first visit to a profile with mods opens Installed', () => {
    render(AddonsTab, { props: { ...props, hasInstalledMods: true } });
    expect(screen.getByRole('tab', { name: 'Installed' }).getAttribute('aria-selected')).toBe(
      'true',
    );
    expect(screen.getByLabelText('Filter installed mods')).toBeTruthy();
  });

  // Before the profile's mods are counted (a start, a profile switch) the answer is not "none":
  // Installed shows what is there — and here, with nothing, the list's full drop area.
  it('a first visit before the mods are counted opens Installed, whose empty list holds the drop area', async () => {
    render(AddonsTab, { props: { ...props, hasInstalledMods: null } });
    expect(screen.getByRole('tab', { name: 'Installed' }).getAttribute('aria-selected')).toBe(
      'true',
    );
    await waitFor(() => expect(screen.getByTestId('file-dropzone').dataset.variant).toBe('full'));
    expect(screen.getByTestId('list-empty').contains(screen.getByTestId('file-dropzone'))).toBe(
      true,
    );
  });

  // The dropzone rule (spec D11, DESIGN.md §14): a strip above the catalog and a listed Installed
  // view; an empty Installed list holds the one full drop area instead.
  it.each([
    'Mods',
    'Resource packs',
    'Data packs (Beta)',
  ])('an empty %s Installed list shows the full drop area instead of the strip', async (kindTab) => {
    render(AddonsTab, { props });
    await fireEvent.click(await screen.findByRole('tab', { name: kindTab }));
    expect(screen.getByTestId('file-dropzone').dataset.variant).toBe('strip');
    await fireEvent.click(screen.getByRole('tab', { name: 'Installed' }));
    await waitFor(() => expect(screen.getByTestId('file-dropzone').dataset.variant).toBe('full'));
    expect(screen.getAllByTestId('file-dropzone')).toHaveLength(1);
    expect(screen.getByTestId('list-empty').contains(screen.getByTestId('file-dropzone'))).toBe(
      true,
    );
    await fireEvent.click(screen.getByRole('tab', { name: 'Browse' }));
    expect(screen.getAllByTestId('file-dropzone')).toHaveLength(1);
    expect(screen.getByTestId('file-dropzone').dataset.variant).toBe('strip');
  });

  it('the strip overlays the content area below it', () => {
    render(AddonsTab, { props });
    expect(overlayHost()?.querySelector('.overflow-y-auto')).not.toBeNull();
  });

  it('offers the source picker on Browse only', async () => {
    render(AddonsTab, { props });
    expect(screen.getByRole('combobox', { name: 'Mod source' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('tab', { name: 'Installed' }));
    expect(screen.queryByRole('combobox', { name: 'Mod source' })).toBeNull();
  });

  it('switching kind does not auto-mount Installed sub-view (no premature IPC)', async () => {
    render(AddonsTab, { props });

    // Switch through all non-mod kinds without opening the Installed tab.
    await fireEvent.click(screen.getByRole('tab', { name: 'Resource packs' }));
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));

    // Browse is still the active sub-tab.
    await waitFor(() => {
      expect(screen.getByRole('tab', { name: 'Browse' }).getAttribute('aria-selected')).toBe(
        'true',
      );
    });

    // InstalledAssetsView was never mounted — assert on its unique "Check for
    // updates" button. (assetsList is no longer a valid mount signal: the Browse
    // pane now calls it on mount for non-mod kinds to render installed badges.)
    expect(screen.queryByRole('button', { name: 'Check for updates' })).toBeNull();
  });

  it('shows the Data packs tab with its dropzone and the full source picker', async () => {
    render(AddonsTab, { props });
    const tab = await screen.findByRole('tab', { name: 'Data packs (Beta)' });
    await fireEvent.click(tab);
    await waitFor(() => {
      expect(
        screen.getByRole('tab', { name: 'Data packs (Beta)' }).getAttribute('aria-selected'),
      ).toBe('true');
    });
    expect(screen.getByTestId('file-dropzone')).toBeTruthy();
    // The CurseForge datapack version path is implemented (spec §13.1's
    // interim hiding was removed with it), so the datapack kind keeps the
    // ordinary Modrinth + CurseForge source picker.
    expect(screen.getByTestId('browse-source-select')).toBeTruthy();
  });

  it('hides the Data packs tab on a pre-1.13 instance and evicts the active kind', async () => {
    vi.mocked(commands.instanceSupportsDatapacks).mockResolvedValue({
      status: 'ok',
      data: false,
    });
    try {
      render(AddonsTab, { props: { ...props, mcVersion: '1.12.2', loader: 'forge' } });
      await waitFor(() => {
        expect(screen.queryByRole('tab', { name: 'Data packs (Beta)' })).toBeNull();
      });
      // The other three kinds are untouched.
      expect(screen.getByRole('tab', { name: 'Mods' })).toBeTruthy();
      expect(screen.getByRole('tab', { name: 'Shaders' })).toBeTruthy();
    } finally {
      vi.mocked(commands.instanceSupportsDatapacks).mockResolvedValue({
        status: 'ok',
        data: true,
      });
    }
  });

  it('both tablists (content-kind switch + sub-tabs) have an accessible name', () => {
    render(AddonsTab, { props });
    const tablists = screen.getAllByRole('tablist');
    expect(tablists.length).toBeGreaterThanOrEqual(2);
    for (const tl of tablists) {
      expect(tl.getAttribute('aria-label')).toBeTruthy();
    }
  });

  it('on Forge offers Oculus and OptiFine but not Iris', async () => {
    vi.mocked(commands.modsVersions).mockImplementation(versionsFor(`${OCULUS}:forge`) as never);
    render(AddonsTab, { props: { ...props, loader: 'forge' } });
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Oculus' })).toBeTruthy();
    });
    expect(screen.getByRole('button', { name: /OptiFine/ })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Iris' })).toBeNull();
    expect(screen.getByText('Shaders need a shader loader to run — install one:')).toBeTruthy();
  });

  it('on NeoForge 1.21.1 offers only Iris, since Oculus has no version for it', async () => {
    vi.mocked(commands.modsVersions).mockImplementation(versionsFor(`${IRIS}:neoforge`) as never);
    render(AddonsTab, { props: { ...props, loader: 'neoforge', mcVersion: '1.21.1' } });
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    expect(await screen.findByRole('button', { name: 'Iris' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Oculus' })).toBeNull();
    expect(screen.queryByRole('button', { name: /OptiFine/ })).toBeNull();
  });

  it('clicking Oculus jumps to the Mods segment and deep-links the Oculus project', async () => {
    vi.mocked(commands.modsVersions).mockImplementation(versionsFor(`${OCULUS}:forge`) as never);
    render(AddonsTab, { props: { ...props, loader: 'forge' } });
    await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
    const oculus = await screen.findByRole('button', { name: 'Oculus' });
    // openOculus deep-links the Oculus Modrinth project (GchcoXML) into the
    // freshly-mounted mod browser, which consumes modBrowseOpenProject on mount.
    await fireEvent.click(oculus);
    await waitFor(() => {
      expect(screen.getByRole('tab', { name: 'Mods' }).getAttribute('aria-selected')).toBe('true');
    });
    // The mod browser consumed the deep-link and opened the detail modal — this
    // proves openOculus set modBrowseOpenProject (the rune is cleared on consume,
    // so we assert on the resulting modal, mirroring the Iris test).
    const { commands: c } = await import('$lib/ipc/bindings');
    await waitFor(() => {
      expect(vi.mocked(c.modsProject)).toHaveBeenCalledWith('modrinth', 'GchcoXML');
    });
  });

  it('hides the hint entirely when an applicable shader loader is already installed', async () => {
    // Iris already installed on a Fabric instance → no banner.
    vi.mocked(commands.modsListInstalled).mockResolvedValue({
      status: 'ok',
      data: [
        {
          filename: 'iris-mc1.20.1-1.7.0.jar',
          sha1: 'a',
          source: 'modrinth',
          project_id: 'YL57xq9U',
          version_id: null,
          name: 'Iris',
          version_number: null,
          installed_at: '2026-06-14T00:00:00Z',
          enabled: true,
        },
      ],
    });
    try {
      // Iris HAS a version here, so a broken "installed" rule would show its button.
      vi.mocked(commands.modsVersions).mockImplementation(versionsFor(`${IRIS}:fabric`) as never);
      render(AddonsTab, { props }); // fabric
      await fireEvent.click(screen.getByRole('tab', { name: 'Shaders' }));
      await waitFor(() => expect(commands.modsVersions).toHaveBeenCalled());
      await waitFor(() => expect(commands.modsListInstalled).toHaveBeenCalled());
      await new Promise((r) => setTimeout(r, 350)); // past the pending delay
      expect(screen.queryByTestId('shader-loader-hint')).toBeNull();
    } finally {
      // Restore the factory default even if an assertion throws, so a failure
      // here cannot cascade into later tests (afterEach's clearAllMocks does
      // not reset mock implementations).
      vi.mocked(commands.modsListInstalled).mockResolvedValue({ status: 'ok', data: [] });
    }
  });

  it("puts the active kind's explainer at the end of the kind row, and it follows the tab", async () => {
    render(AddonsTab, { props });
    const row = document.querySelector('[data-tour-ctx="addons-kind-switch"]') as HTMLElement;
    // Inside the tour anchor, so the kindSwitch spotlight covers it too.
    const mods = await screen.findByRole('button', { name: /what are mods\?/i });
    expect(row.contains(mods)).toBe(true);
    await fireEvent.click(screen.getByRole('tab', { name: 'Resource packs' }));
    const rp = await screen.findByRole('button', { name: /what are resource packs\?/i });
    expect(row.contains(rp)).toBe(true);
    expect(screen.queryByRole('button', { name: /what are mods\?/i })).toBeNull();
  });

  it('shows exactly one data pack explainer on the Data packs tab, in Browse and in Installed', async () => {
    render(AddonsTab, { props });
    await fireEvent.click(await screen.findByRole('tab', { name: 'Data packs (Beta)' }));
    await waitFor(() => {
      expect(screen.getAllByRole('button', { name: /what are data packs\?/i })).toHaveLength(1);
    });
    await fireEvent.click(screen.getByRole('tab', { name: 'Installed' }));
    await screen.findByTestId('installed-datapacks');
    expect(screen.getAllByRole('button', { name: /what are data packs\?/i })).toHaveLength(1);
  });
});
