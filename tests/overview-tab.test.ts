import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('$lib/ipc/bindings', () => ({
  commands: {
    modpacksCheckUpdates: vi.fn(),
    friendStatus: vi.fn(async () => ({
      status: 'ok',
      data: { last: null, added: 0, removed: 0, updated: 0, version_changed: false },
    })),
  },
}));

import { whatsNewState } from '$lib/changelog/whats-new.svelte';
import { locale } from '$lib/i18n';
import { hasSeen, markSeen, OVERVIEW_STEPS } from '$lib/onboarding/contextual-tours';
import { tourState } from '$lib/onboarding/state.svelte';
import { attentionCollapse } from '$lib/overview/attention-collapse.svelte';
import OverviewTab from '$lib/overview/OverviewTab.svelte';
import { serversUi } from '$lib/servers/servers-ui.svelte';
import { hideTooltip, tooltipState } from '$lib/ui/tooltip/tooltip-controller.svelte';
import { revealTooltip } from './test-utils/reveal-tooltip';

beforeEach(() => {
  attentionCollapse.reset();
  // Hygiene, not a load-bearing fix: every render below inherits
  // `installedStats.total: 18`, so the localization row — and the one-step tour
  // anchored on it — is mountable in all ~30 of them. Nothing collides with the
  // stray popover today (removing this line still leaves the file green, since
  // the first render simply burns the tour for the rest of it), but the three
  // tour tests below call `localStorage.clear()`, and there is no global
  // localStorage reset in tests/vitest.setup.ts. Re-seeding per test is what
  // keeps the file order-independent under `--sequence.shuffle`.
  markSeen('overview');
});

// Both are module-level singletons shared by every test in this file, and the
// tour tests below write to them — reset unconditionally so a failure mid-test
// can't leak "the main tour is up" or "we're in servers mode" into a neighbour.
afterEach(() => {
  tourState.active = false;
  serversUi.setMode('client');
  whatsNewState.entries = null;
});

const noErrors = {
  listAccounts: null,
  remove: null,
  instances: null,
  versions: null,
};
const playtimeEmpty = {
  total_seconds: 0,
  session_count: 0,
  last_session_seconds: 0,
  last_session_unix_ms: null,
};
const stats = { total: 18, enabled: 18, disabled: 0 };

const fabricInst = {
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
  integrity: {
    healthy: true,
    checked_unix_ms: Date.now(),
    categories: [],
    problem_count: 0,
    forge_installer: null,
  },
  imported_from: null,
  created_from_server: null,
  from_friend: false,
  java: null,
};

const baseProps = {
  installedStats: stats,
  playtime: playtimeEmpty,
  incompatibleCount: 0,
  missingModsCount: 0,
  running: false,
  installing: false,
  exited: null,
  installError: null,
  modsError: null,
  errors: noErrors,
  onOpenSettings: () => {},
  onExport: () => {},
  onOpenPackDrawer: () => {},
  onNavInstalled: () => {},
  onNavBrowse: () => {},
  onDismissError: () => {},
  onRetryError: () => {},
  onDismissInstallError: () => {},
  onDismissModsError: () => {},
  onOpenLogs: () => {},
  onOpenServers: () => {},
  onOpenLocalization: () => {},
  l10nLang: 'ru_ru',
};

describe('OverviewTab', () => {
  it('shows the no-instance placeholder when none is selected', () => {
    const { getByText } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: null },
    });
    expect(getByText(/No instance selected/i)).toBeTruthy();
  });

  it('renders the header and no attention panel for a clean instance', () => {
    const { getByTestId, queryByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst },
    });
    expect(getByTestId('overview-instance-header')).toBeTruthy();
    expect(queryByTestId('overview-attention')).toBeNull();
    expect(queryByTestId('overview-modpack-card')).toBeNull();
  });

  it('renders the attention panel when there are incompatible mods', () => {
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, incompatibleCount: 2 },
    });
    expect(getByTestId('overview-attention-incompatible')).toBeTruthy();
  });

  it('routes the incompatible attention action to the Installed issues view', async () => {
    const onNavInstalled = vi.fn();
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, incompatibleCount: 1, onNavInstalled },
    });
    await fireEvent.click(getByTestId('overview-attention-incompatible'));
    expect(onNavInstalled).toHaveBeenCalledOnce();
    // Incompatibility is part of the one problem view (spec §6.2).
    expect(onNavInstalled).toHaveBeenCalledWith('issues');
  });

  it('renders the Modpack card only for pack instances', () => {
    const pack = {
      ...fabricInst,
      mrpack_name: 'All the Mods 9',
      mrpack_version: '0.2.60',
      mrpack_project_id: 'p1',
      mrpack_source: 'modrinth' as const,
    };
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: pack },
    });
    expect(getByTestId('overview-modpack-card')).toBeTruthy();
  });

  it('enables the Optimise button on a loader instance', () => {
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, onOptimise: vi.fn() },
    });
    expect((getByTestId('optimise-btn') as HTMLButtonElement).disabled).toBe(false);
  });

  it('disables the Optimise button on a vanilla instance', () => {
    const vanilla = { ...fabricInst, loader: 'vanilla' as const, loader_version: null };
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: vanilla, onOptimise: vi.fn() },
    });
    expect((getByTestId('optimise-btn') as HTMLButtonElement).disabled).toBe(true);
  });

  it('gives the vanilla Optimise block a reachable reason, not a native title', () => {
    const vanilla = { ...fabricInst, loader: 'vanilla' as const, loader_version: null };
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: vanilla, onOptimise: vi.fn() },
    });
    const btn = getByTestId('optimise-btn') as HTMLButtonElement;
    // DESIGN.md §5 bans title=; a disabled button fires no pointer events, so
    // the reason has to live on a focusable wrapper.
    expect(btn.getAttribute('title')).toBeNull();
    const wrap = btn.parentElement as HTMLElement;
    expect(wrap.tagName).toBe('SPAN');
    expect(wrap.getAttribute('tabindex')).toBe('0');

    revealTooltip(wrap);
    expect(tooltipState.visible).toBe(true);
    expect(tooltipState.text).toBe('Add a mod loader (Fabric/Forge/…) to use Optimise');
    // Supplementary, not the accessible name — the button's label already names it.
    expect(wrap.hasAttribute('aria-describedby')).toBe(false);
    hideTooltip();
  });

  it('says nothing when Optimise is merely resolving', () => {
    // `optimiseResolving` disables the button too, but that is busy, not
    // blocked — a "add a mod loader" card there would be a false statement.
    const { getByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        optimiseResolving: true,
        onOptimise: vi.fn(),
      },
    });
    const wrap = getByTestId('optimise-btn').parentElement as HTMLElement;
    revealTooltip(wrap);
    expect(tooltipState.visible).toBe(false);
    hideTooltip();
  });

  it('surfaces an integrity attention row for an unhealthy instance', () => {
    const unhealthy = {
      ...fabricInst,
      integrity: {
        healthy: false,
        checked_unix_ms: Date.now(),
        categories: [],
        problem_count: 3,
        forge_installer: null,
      },
    };
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: unhealthy },
    });
    expect(getByTestId('overview-attention-integrity')).toBeTruthy();
  });

  it('renders installError with a working dismiss button', async () => {
    const onDismissInstallError = vi.fn();
    const { getByText, getByRole } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        installError: 'boom',
        onDismissInstallError,
      },
    });
    expect(getByText('boom')).toBeTruthy();
    await fireEvent.click(getByRole('button', { name: 'Dismiss error' }));
    expect(onDismissInstallError).toHaveBeenCalledOnce();
  });

  it("stands the Java rescue in for the line when Lucerna's Java could not be had", () => {
    const { getByTestId, getAllByText } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        installError: 'no runtime',
        javaProblem: {
          kind: 'jre_unavailable',
          component: 'java-runtime-delta',
          major: 21,
          stage: 'installer_tools',
          reason: {
            kind: 'download',
            cause: {
              kind: 'network',
              url: 'https://piston-meta.mojang.com/x',
              failure: { kind: 'unreachable' },
              details: 'offline',
            },
          },
        },
      },
    });
    expect(getByTestId('java-rescue-installer')).toBeTruthy();
    // Said once, inside the rescue — not again as the plain line.
    expect(getAllByText('no runtime')).toHaveLength(1);
  });

  it('sends each Configuration row to its own Settings field', async () => {
    const seen: (string | null | undefined)[] = [];
    const { getByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        onOpenSettings: (field?: string | null) => seen.push(field),
      },
    });
    await fireEvent.click(getByTestId('overview-config-header'));
    await fireEvent.click(getByTestId('overview-config-mc'));
    await fireEvent.click(getByTestId('overview-config-loader'));
    await fireEvent.click(getByTestId('overview-config-memory'));
    expect(seen).toEqual([null, 'mc', 'loader', 'memory']);
  });

  // A Configuration row's label overrides its visible text, so it has to carry
  // the current value — otherwise a screen-reader user hears "Edit Minecraft in
  // the instance settings" and never learns which version is set.
  it('names each Configuration row with its current value', () => {
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst },
    });
    expect(getByTestId('overview-config-mc').getAttribute('aria-label')).toContain('1.21.1');
    expect(getByTestId('overview-config-loader').getAttribute('aria-label')).toContain('0.16.5');
    expect(getByTestId('overview-config-memory').getAttribute('aria-label')).toContain('2048');
  });

  it('sends the Integrity card to the integrity section', async () => {
    const seen: (string | null | undefined)[] = [];
    const { getByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        onOpenSettings: (field?: string | null) => seen.push(field),
      },
    });
    await fireEvent.click(getByTestId('overview-integrity'));
    expect(seen).toEqual(['integrity']);
  });

  it('sends the attention panel’s version and integrity items to Settings', async () => {
    const seen: (string | null | undefined)[] = [];
    const { getAllByRole } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: { ...fabricInst, mc_version: '' },
        onOpenSettings: (field?: string | null) => seen.push(field),
      },
    });
    const pick = getAllByRole('button').find((b) => /version/i.test(b.textContent ?? ''));
    expect(pick).toBeTruthy();
    await fireEvent.click(pick as HTMLElement);
    expect(seen).toContain('mc');
  });

  it('drops the secondary navigation buttons the cards used to carry', () => {
    const { queryByRole } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst },
    });
    expect(queryByRole('button', { name: /^Manage$/ })).toBeNull();
    expect(queryByRole('button', { name: /^Installed$/ })).toBeNull();
    // Anchored on purpose: the deleted buttons read exactly "Open Manage to
    // check" / "… to repair", and the anchors keep this faithful to them rather
    // than to whatever else the card happens to say.
    expect(queryByRole('button', { name: /^Open Manage to (check|repair)$/ })).toBeNull();
  });

  it('sends the mods stats row to the installed list', async () => {
    let installed = 0;
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, onNavInstalled: () => installed++ },
    });
    await fireEvent.click(getByTestId('overview-mods-stats'));
    await fireEvent.click(getByTestId('overview-mods-header'));
    expect(installed).toBe(2);
  });

  it('sends the empty mods card to the browser instead', async () => {
    let browse = 0;
    const { getByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        installedStats: { total: 0, enabled: 0, disabled: 0 },
        onNavBrowse: () => browse++,
      },
    });
    await fireEvent.click(getByTestId('overview-mods-empty'));
    await fireEvent.click(getByTestId('overview-mods-header'));
    expect(browse).toBe(2);
  });

  // Counts not known yet (the first read still running, another profile's still held, a
  // failed read): dashes, as the card's problem and update counts already show — never
  // «No mods installed yet», which the card said at every start (2026-10-06 regression, O1).
  it('shows dashes, not «no mods», while the counts are not known', async () => {
    let installed = 0;
    const { getByTestId, queryByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        installedStats: null,
        onNavInstalled: () => installed++,
      },
    });
    expect(queryByTestId('overview-mods-empty')).toBeNull();
    const row = getByTestId('overview-mods-stats');
    expect(row.textContent?.match(/—/g)?.length).toBe(3);
    expect(queryByTestId('overview-localization')).toBeNull();
    await fireEvent.click(row);
    await fireEvent.click(getByTestId('overview-mods-header'));
    expect(installed).toBe(2);
  });

  it('shows the localization row once mods are installed', () => {
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst },
    });
    expect(getByTestId('overview-localization')).toBeTruthy();
  });

  it('hides the localization row when no mods are installed', () => {
    const { queryByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        installedStats: { total: 0, enabled: 0, disabled: 0 },
      },
    });
    expect(queryByTestId('overview-localization')).toBeNull();
  });

  it('opens localization when the row is clicked', async () => {
    let opened = 0;
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, onOpenLocalization: () => opened++ },
    });
    await fireEvent.click(getByTestId('overview-localization'));
    expect(opened).toBe(1);
  });

  // Regression coverage: measuring against the wrong language and reporting
  // a bare percentage is how the original bug hid itself (81% in the modal
  // for ru_ru, 100% on this row — because the row silently measured en_us
  // instead). The row must always say which language its number is for.
  it('names the language the translation percent was measured against', () => {
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, l10nPercent: 81, l10nLang: 'ru_ru' },
    });
    expect(getByTestId('overview-localization').textContent).toContain('ru_ru');
    expect(getByTestId('overview-localization').textContent).toContain('81%');
  });

  it('updates the row label when the shared language changes', async () => {
    const { getByTestId, rerender } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, l10nPercent: 81, l10nLang: 'ru_ru' },
    });
    expect(getByTestId('overview-localization').textContent).toContain('ru_ru');

    await rerender({
      ...baseProps,
      activeInstance: fabricInst,
      l10nPercent: 42,
      l10nLang: 'de_de',
    });
    expect(getByTestId('overview-localization').textContent).toContain('de_de');
    expect(getByTestId('overview-localization').textContent).not.toContain('ru_ru');
  });
});

// Plan §5b V1 (screenshot 11, pre-existing F11): the header said «Ready to play» right above
// «5 mods will stop the game from starting». The pill follows the page pre-flight the attention
// item reads: blocking → not ready; not answered yet (`problemCount` null, "—") → no claim.
describe('OverviewTab readiness pill', () => {
  const pill = () => screen.getByTestId('overview-status-pill');

  it('is not «Ready to play» while mods stop the game', () => {
    render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, blockingModsCount: 5, problemCount: 5 },
    });
    expect(pill().getAttribute('data-status')).toBe('mods_blocking');
    expect(screen.getByTestId('overview-attention-mods_blocking')).toBeTruthy();
  });

  it('claims nothing about readiness before the pre-flight has answered', () => {
    render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, problemCount: null },
    });
    expect(pill().getAttribute('data-status')).toBe('mods_unknown');
  });

  // Plan §5b V2 (carried from V1): a pre-flight that could not run is not one that has not run
  // yet — the pill's tooltip says it failed, and why.
  it('says the mods could not be checked, and why, when the pre-flight failed', () => {
    render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        problemCount: null,
        modsCheckError: 'instance.json is unreadable',
      },
    });
    expect(pill().getAttribute('data-status')).toBe('mods_unknown');
    revealTooltip(pill());
    expect(tooltipState.text).toContain('instance.json is unreadable');
    hideTooltip();
  });

  it('is ready once the pre-flight found nothing that stops the game', () => {
    render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, incompatibleCount: 1, problemCount: 1 },
    });
    expect(pill().getAttribute('data-status')).toBe('ready');
  });
});

// Plan §5b V1: a profile is «профиль» in Russian — «сборка» is a modpack.
describe('OverviewTab — a dependency check that could not run', () => {
  it('names the profile, in Russian too', () => {
    locale.set('ru');
    try {
      render(OverviewTab, {
        props: { ...baseProps, activeInstance: fabricInst, preflightUnknown: true },
      });
      expect(screen.getByTestId('overview-attention-preflight_unknown').textContent).toContain(
        'Не удалось проверить зависимости этого профиля',
      );
    } finally {
      locale.set('en');
    }
  });
});

describe('OverviewTab attention dismiss', () => {
  it('hides the panel and shows the restore triangle when collapsed', () => {
    attentionCollapse.setCollapsed('i1', true);
    const { queryByTestId, getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, incompatibleCount: 2 },
    });
    expect(queryByTestId('overview-attention')).toBeNull();
    expect(getByTestId('overview-attention-restore')).toBeTruthy();
  });

  it('restores the panel when the triangle is clicked', async () => {
    attentionCollapse.setCollapsed('i1', true);
    const { getByTestId, queryByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, incompatibleCount: 2 },
    });
    expect(queryByTestId('overview-attention')).toBeNull();
    await fireEvent.click(getByTestId('overview-attention-restore'));
    expect(getByTestId('overview-attention')).toBeTruthy();
    expect(queryByTestId('overview-attention-restore')).toBeNull();
  });

  it('collapses the panel when the dismiss X is clicked', async () => {
    const { getByTestId, queryByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, incompatibleCount: 2 },
    });
    expect(getByTestId('overview-attention')).toBeTruthy();
    await fireEvent.click(getByTestId('overview-attention-dismiss'));
    expect(queryByTestId('overview-attention')).toBeNull();
    expect(getByTestId('overview-attention-restore')).toBeTruthy();
  });
});

// The store the translations live in is global, so an instance drifts out of
// step without anyone touching it — a friend's import or a translation made
// elsewhere leaves this instance's pack stale, or never built at all. The badge
// is the only passive tell, so its presence has to be pinned in both
// directions: silent when there is nothing to say, loud when there is.
describe('OverviewTab localization badge', () => {
  it('shows no badge when the state is omitted or null', () => {
    const omitted = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, l10nPercent: 81 },
    });
    expect(omitted.queryByTestId('l10n-badge')).toBeNull();

    const explicitNull = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, l10nPercent: 81, l10nBadge: null },
    });
    expect(explicitNull.queryByTestId('l10n-badge')).toBeNull();
  });

  it('badges the row when the pack was never applied to this instance', () => {
    const { getByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        l10nPercent: 81,
        l10nBadge: 'not_applied',
      },
    });
    expect(getByTestId('l10n-badge').textContent).toContain('not applied');
  });

  it('badges the row when the applied pack has gone stale', () => {
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, l10nPercent: 81, l10nBadge: 'outdated' },
    });
    expect(getByTestId('l10n-badge').textContent).toContain('outdated');
  });
});

describe('OverviewTab version-error Reload', () => {
  it('renders a Reload button for the versions error and calls onRetryError', async () => {
    const onRetryError = vi.fn();
    render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: null,
        errors: { ...noErrors, versions: 'Network error fetching …' },
        onRetryError,
      },
    });
    const btn = screen.getByRole('button', { name: 'Reload' });
    await fireEvent.click(btn);
    expect(onRetryError).toHaveBeenCalledWith('versions');
  });

  it('does not render a Reload button for a non-retryable error (instances)', () => {
    render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: null,
        errors: { ...noErrors, instances: 'cannot list instances' },
        onRetryError: () => {},
      },
    });
    expect(screen.queryByRole('button', { name: 'Reload' })).toBeNull();
  });

  it('disables the Reload button while a retry is in flight', () => {
    render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: null,
        errors: { ...noErrors, versions: 'Network error fetching …' },
        versionsRetrying: true,
      },
    });
    expect(screen.getByRole('button', { name: 'Reload' }).hasAttribute('disabled')).toBe(true);
  });
});

// Overview is the DEFAULT main tab, so unlike every other contextual-tour host
// it is already mounted at startup, racing initOnboarding's two awaited IPC
// round-trips. ContextualTour's own deferral is mount-time only, so a plain
// unconditional mount here would either open on top of the main tour or defer
// once and stay inert until the user happened to switch tabs away and back.
// Hence the REACTIVE gate — and hence these tests, which pin each of its
// conjuncts to the failure it exists to prevent.
describe('OverviewTab contextual tour', () => {
  // The step names its anchor by selector, and ContextualTour.updateRect()
  // degrades a missing one SILENTLY: no spotlight, and a centred popover
  // describing a row that is nowhere on screen. Nothing else in the suite would
  // notice — the tour still mounts and still reads "Got it".
  it('renders the DOM anchor the tour step points at', () => {
    render(OverviewTab, { props: { ...baseProps, activeInstance: fabricInst } });
    const selectors = OVERVIEW_STEPS.map((s) => s.targetSelector).filter(
      (s): s is string => typeof s === 'string',
    );
    expect(selectors).toHaveLength(OVERVIEW_STEPS.length);
    for (const sel of selectors) {
      expect(document.querySelector(sel), sel).not.toBeNull();
    }
  });

  it('overview tour waits out the main tour, then fires on its completion', async () => {
    localStorage.clear(); // this test needs the tour unseen
    tourState.active = true;
    render(OverviewTab, { props: { ...baseProps, activeInstance: fabricInst } });
    await tick();
    expect(screen.queryByTestId('contextual-tour-popover')).toBeNull();

    tourState.active = false;
    await tick();
    await tick();
    expect(screen.getByTestId('contextual-tour-popover')).toBeTruthy();
    expect(hasSeen('overview')).toBe(false); // fired, not yet finished
  });

  // In servers mode the whole client panel is class:hidden (display:none), not
  // {#if}-removed — so a tour activating in here would paint nothing, set
  // the top of the layer stack (taking every Escape), and be burned
  // unseen by the first Escape the user pressed to close something else.
  it('does not fire in servers mode, where the client panel is display:none', async () => {
    localStorage.clear();
    serversUi.setMode('servers');
    render(OverviewTab, { props: { ...baseProps, activeInstance: fabricInst } });
    await tick();
    await tick();
    expect(screen.queryByTestId('contextual-tour-popover')).toBeNull();
    expect(hasSeen('overview')).toBe(false);
  });

  // Same gate the localization row itself renders under: no mods, no row, so
  // nothing for the single step to anchor on.
  it('does not fire when the instance has no mods, so the row is absent', async () => {
    localStorage.clear();
    render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        installedStats: { total: 0, enabled: 0, disabled: 0 },
      },
    });
    await tick();
    await tick();
    expect(screen.queryByTestId('contextual-tour-popover')).toBeNull();
    // Absence alone is too weak a claim: a regression that mounted the block
    // and immediately unmounted it would burn the tour PERMANENTLY via
    // ContextualTour's onDestroy microtask, while the query above still read
    // null. "Suppressed" has to mean "still armed for its next chance".
    expect(hasSeen('overview')).toBe(false);
  });

  // installedStats and activeInstance are separate signals fed by an async
  // refresh, so "no instance selected" can be on screen for a flush while the
  // previous instance's count is still ≥ 1 — and the placeholder branch renders
  // no localization row at all. Without this conjunct the tour would open a
  // full-screen dim and a centred popover about a row that isn't there, then
  // burn itself on "Got it".
  it('does not fire with no instance selected, where the row is absent', async () => {
    localStorage.clear();
    render(OverviewTab, { props: { ...baseProps, activeInstance: null } });
    await tick();
    await tick();
    expect(screen.queryByTestId('contextual-tour-popover')).toBeNull();
    expect(hasSeen('overview')).toBe(false); // suppressed, not burned — see above
  });

  // The post-update changelog offer (checkWhatsNew) and this tour both fire at
  // startup on the default tab. The user clicked for the changelog; the
  // passive hint yields to it (the host's screenOwnedElsewhere() gate) and
  // comes back after.
  it('does not fire while the changelog dialog is open', async () => {
    localStorage.clear();
    whatsNewState.entries = [{ version: '0.23.0', added: ['x'] }] as never;
    render(OverviewTab, { props: { ...baseProps, activeInstance: fabricInst } });
    await tick();
    await tick();
    expect(screen.queryByTestId('contextual-tour-popover')).toBeNull();
    expect(hasSeen('overview')).toBe(false);
  });

  // The half that is easy to get wrong. Yielding is implemented by the reactive
  // gate dropping the block, which routes through ContextualTour's onDestroy —
  // whose whole job is to burn a tour whose host went away. Burning here would
  // mean the user reads the changelog once and NEVER sees this tour, on any
  // later launch. Suppressed must keep meaning "still armed".
  it('is not burned when the changelog opens mid-tour, and fires again after it closes', async () => {
    localStorage.clear();
    render(OverviewTab, { props: { ...baseProps, activeInstance: fabricInst } });
    await tick();
    await tick();
    expect(screen.getByTestId('contextual-tour-popover')).toBeTruthy();

    whatsNewState.entries = [{ version: '0.23.0', added: ['x'] }] as never;
    await tick();
    await tick();
    await new Promise((r) => queueMicrotask(() => r(null))); // past onDestroy's microtask
    expect(screen.queryByTestId('contextual-tour-popover')).toBeNull();
    expect(hasSeen('overview')).toBe(false);

    whatsNewState.entries = null;
    await tick();
    await tick();
    expect(screen.getByTestId('contextual-tour-popover')).toBeTruthy();
  });
});

describe('OverviewTab — mods problems', () => {
  it('names mods that stop the game and routes to the Issues view', async () => {
    const onNavInstalled = vi.fn();
    const { getByTestId, queryByTestId } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        blockingModsCount: 1,
        incompatibleCount: 2,
        onNavInstalled,
      },
    });
    // ONE mods item: what stops the game — the «may not work» count is not repeated.
    expect(queryByTestId('overview-attention-incompatible')).toBeNull();
    expect(getByTestId('overview-attention-mods_blocking').textContent).toContain(
      '1 mod will stop the game from starting',
    );
    await fireEvent.click(getByTestId('overview-attention-mods_blocking'));
    expect(onNavInstalled).toHaveBeenCalledWith('issues');
  });

  it('says «may not work» when nothing blocks', () => {
    const { getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, incompatibleCount: 3 },
    });
    expect(getByTestId('overview-attention-incompatible').textContent).toContain(
      '3 mods may not work',
    );
  });

  it('adds problems and updates to the Mods card, "—" for what is not known', () => {
    const { unmount } = render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        problemCount: 3,
        blockingModsCount: 1,
        updateCount: 2,
      },
    });
    const zone = screen.getByTestId('overview-mods-health');
    expect(zone.textContent).toMatch(/Problems:\s*3/);
    expect(zone.textContent).toMatch(/Updates:\s*2/);
    unmount();
    render(OverviewTab, { props: { ...baseProps, activeInstance: fabricInst } });
    const unknown = screen.getByTestId('overview-mods-health');
    expect(unknown.textContent).toMatch(/Problems:\s*—/);
    expect(unknown.textContent).toMatch(/Updates:\s*—/);
  });

  it('the health row opens Installed on Issues only when there are problems', async () => {
    const onNavInstalled = vi.fn();
    const { unmount } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, problemCount: 2, onNavInstalled },
    });
    await fireEvent.click(screen.getByTestId('overview-mods-health'));
    expect(onNavInstalled).toHaveBeenLastCalledWith('issues');
    unmount();
    render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, problemCount: 0, onNavInstalled },
    });
    await fireEvent.click(screen.getByTestId('overview-mods-health'));
    expect(onNavInstalled).toHaveBeenLastCalledWith(undefined);
  });
});

describe('OverviewTab — a chosen Java that cannot be used', () => {
  it('offers «Choose another Java», naming where that Java was chosen', async () => {
    const onChooseJava = vi.fn();
    render(OverviewTab, {
      props: {
        ...baseProps,
        activeInstance: fabricInst,
        installError: "The Java chosen for this instance can't be used (/opt/jdk/bin/java).",
        javaUnusableOrigin: { kind: 'instance' },
        onChooseJava,
      },
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Choose another Java' }));
    expect(onChooseJava).toHaveBeenCalledWith({ kind: 'instance' });
  });

  it('offers nothing of the kind for another install error', () => {
    render(OverviewTab, {
      props: { ...baseProps, activeInstance: fabricInst, installError: "Couldn't reach a site." },
    });
    expect(screen.queryByRole('button', { name: 'Choose another Java' })).toBeNull();
  });
});

describe('OverviewTab — Forge files that are only notes (spec 2026-10-18)', () => {
  it('raise no attention item, and the card says no damage was found', () => {
    const notesOnly = {
      ...fabricInst,
      integrity: {
        healthy: false,
        checked_unix_ms: Date.now(),
        categories: [
          {
            category: 'libraries' as const,
            total: 40,
            ok: 37,
            missing: 0,
            corrupt: 0,
            built_differently: 3,
          },
        ],
        problem_count: 3,
        forge_installer: null,
      },
    };
    const { queryByTestId, getByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: notesOnly },
    });
    expect(queryByTestId('overview-attention-integrity')).toBeNull();
    expect(getByTestId('overview-integrity-notes').textContent).toMatch(/No damage found/);
  });
});

describe('OverviewTab — Forge files not checked (spec 2026-10-18)', () => {
  it('the card says no damage was found and that Forge files were not checked', () => {
    const unchecked = {
      ...fabricInst,
      integrity: {
        healthy: false,
        checked_unix_ms: Date.now(),
        categories: [],
        problem_count: 1,
        forge_installer: 'not_saved' as const,
      },
    };
    const { getByTestId, queryByTestId } = render(OverviewTab, {
      props: { ...baseProps, activeInstance: unchecked },
    });
    expect(queryByTestId('overview-attention-integrity')).toBeNull();
    expect(getByTestId('overview-integrity-notes').textContent).toMatch(
      /Forge's files not checked/,
    );
  });
});

describe('OverviewTab — play with a friend', () => {
  it('has its own card, which opens the window', async () => {
    const onPlayWithFriend = vi.fn();
    render(OverviewTab, { props: { ...baseProps, activeInstance: fabricInst, onPlayWithFriend } });
    await fireEvent.click(await screen.findByTestId('overview-friend-open'));
    expect(onPlayWithFriend).toHaveBeenCalledTimes(1);
  });
});
