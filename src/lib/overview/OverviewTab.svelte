<script lang="ts">
  import type { InstanceWithStatus, JavaOrigin, PlaytimeStats } from '$lib/ipc/bindings';
  import { displayLoader } from '$lib/instances/loader-display';
  import { formatDuration } from '$lib/format/duration';
  import { relativeTime } from '$lib/format/relative-time';
  import { formatDateTime } from '$lib/format/date-time';
  import { isIntegrityStale } from '$lib/instances/integrity-freshness';
  import { summarizeIntegrity } from '$lib/instances/integrity-summary';
  import JavaRescuePanel, { type JavaProblem } from '$lib/java/JavaRescuePanel.svelte';
  import type { ManageFocusField } from '$lib/instances/manage-focus';
  import { openManualDownloads } from '$lib/modpacks/manual/manual-downloads.svelte';
  import { modpackUpdates } from '$lib/modpacks/modpack-updates.svelte';
  import ContextualTour from '$lib/onboarding/ContextualTour.svelte';
  import { OVERVIEW_STEPS } from '$lib/onboarding/contextual-tours';
  import { screenOwnedElsewhere } from '$lib/onboarding/tour-presence';
  import { serverState } from '$lib/servers/server-state.svelte';
  import { serversUi } from '$lib/servers/servers-ui.svelte';
  import { hasDiagnosisIndicator, diagnosisStatus } from '$lib/logs/log-diagnosis.svelte';
  import { locale, t } from '$lib/i18n';
  import CloseButton from '$lib/ui/CloseButton.svelte';
  import { Icon } from '$lib/ui/icons';
  import Spinner from '$lib/ui/Spinner.svelte';
  import StatusBadge from '$lib/ui/cards/StatusBadge.svelte';
  import { tooltip } from '$lib/ui/tooltip';
  import InstanceHeader from './InstanceHeader.svelte';
  import AttentionPanel from './AttentionPanel.svelte';
  import ModpackCard from './ModpackCard.svelte';
  import PlayWithFriendCard from '$lib/friend/PlayWithFriendCard.svelte';
  import { buildAttentionItems, type AttentionKind } from './attention';
  import { attentionCollapse } from './attention-collapse.svelte';
  import { classifyExit } from './exit-status';
  import { bisectState, openBisect } from '$lib/bisect/bisect.svelte';
  import { lineFor } from '$lib/bisect/bisect-view';
  import Landscape from '$lib/theme/Landscape.svelte';

  type ErrorKey = 'listAccounts' | 'remove' | 'instances' | 'versions';

  let {
    activeInstance,
    installedStats,
    playtime,
    incompatibleCount,
    blockingModsCount = 0,
    problemCount = null,
    modsCheckError = null,
    updateCount = null,
    missingModsCount,
    running,
    installing,
    exited,
    installError,
    modsError,
    errors,
    onOpenSettings,
    onExport,
    onOpenPackDrawer,
    onPackUpdated,
    friendRefresh = 0,
    onPlayWithFriend = () => {},
    onNavInstalled,
    onNavBrowse,
    onDismissError,
    onRetryError = () => {},
    versionsRetrying = false,
    onDismissInstallError,
    javaProblem = null,
    onJavaProblem = () => {},
    onJavaSaved = () => {},
    onRuntimeReady = () => {},
    javaUnusableOrigin = null,
    onChooseJava = () => {},
    onDismissModsError,
    onOpenLogs,
    onOpenServers,
    onOptimise = () => {},
    optimiseResolving = false,
    onOpenLocalization,
    l10nPercent = null,
    l10nLang,
    l10nBadge = null,
    preflightUnknown = false,
  }: {
    activeInstance: InstanceWithStatus | null;
    /** This profile's installed-mod counts; null = not known yet ("—"). */
    installedStats: { total: number; enabled: number; disabled: number } | null;
    playtime: PlaytimeStats;
    /** Mods that may not work (compat-only warnings), at the Installed rows' level. */
    incompatibleCount: number;
    /** Mods that stop the launch (the page pre-flight, the Play gate's predicate). */
    blockingModsCount?: number;
    /** Blocking ∪ warning mods; null = the pre-flight has not answered ("—"). */
    problemCount?: number | null;
    /** Why the page pre-flight could not run, when it could not (the readiness pill says so). */
    modsCheckError?: string | null;
    /** Pending updates from the persisted check; null = never checked ("—"). */
    updateCount?: number | null;
    missingModsCount: number;
    running: boolean;
    installing: boolean;
    exited: { code: number; user_requested: boolean; log_path: string } | null;
    installError: string | null;
    modsError: string | null;
    errors: Record<ErrorKey, string | null>;
    /** Open the instance Settings tab, at that field when one is given. */
    onOpenSettings: (field?: ManageFocusField | null) => void;
    onExport: () => void;
    onOpenPackDrawer: () => void;
    onPackUpdated?: () => void;
    /** Moves when the mods may have changed: the friend card counts again. */
    friendRefresh?: number;
    onPlayWithFriend?: () => void;
    onNavInstalled: (filter?: 'issues') => void;
    onNavBrowse: () => void;
    onDismissError: (key: ErrorKey) => void;
    onRetryError?: (key: ErrorKey) => void;
    versionsRetrying?: boolean;
    onDismissInstallError: () => void;
    /** The typed error behind `installError` when the Java rescue answers it;
     *  the rescue then stands in for the plain line. */
    javaProblem?: JavaProblem | null;
    onJavaProblem?: (e: JavaProblem) => void;
    /** A Java was saved for that instance: the page retries its install. */
    onJavaSaved?: (instanceId: string) => void;
    /** Lucerna's runtime was downloaded for that instance. */
    onRuntimeReady?: (instanceId: string) => void;
    /** Where the Java behind `installError` was chosen, when it cannot be used (missing, moved,
     *  not a Java): the line then offers the way back to that choice. */
    javaUnusableOrigin?: JavaOrigin | null;
    onChooseJava?: (origin: JavaOrigin) => void;
    onDismissModsError: () => void;
    onOpenLogs: () => void;
    onOpenServers: () => void;
    onOptimise?: () => void;
    optimiseResolving?: boolean;
    onOpenLocalization: () => void;
    l10nPercent?: number | null;
    /** Target language the coverage percent was measured against, e.g.
     *  `"ru_ru"` — the shared selection owned by +page.svelte (see
     *  LocalizationModal's `lang` prop). Always shown so the number can
     *  never be mistaken for "coverage into whatever the UI happens to be
     *  in right now". */
    l10nLang: string;
    /** `'not_applied'` / `'outdated'` when this instance's translation pack
     *  needs attention, `null` when there is nothing to say. Fed from the same
     *  apply-targets data the "apply in other instances" offer uses, so the two
     *  surfaces can never disagree about an instance's state. */
    l10nBadge?: 'not_applied' | 'outdated' | null;
    /** The dependency pre-flight could not be run for this instance. Owned by
     *  the page, which is where the launch gate runs it. Never blocks a launch
     *  — it only stops "could not check" from reading as "checked and clean". */
    preflightUnknown?: boolean;
  } = $props();

  // An unhealthy integrity result is always an actionable problem (never
  // "stale"); a healthy-but-stale or absent result is shown as "not checked"
  // in the Integrity card, not as an attention problem.
  const integritySummary = $derived(
    activeInstance?.integrity ? summarizeIntegrity(activeInstance.integrity) : null,
  );
  // Notes only (Forge files built differently, or not checked) raise nothing: the Integrity
  // section explains them, and the card says no damage was found (spec 2026-10-18).
  const integrityProblemCount = $derived(
    integritySummary?.state === 'damaged' ? integritySummary.problemCount : 0,
  );

  // What the readiness pill may say about the mods: how many stop the game — the attention
  // item's own count — or null while the page pre-flight has not answered (`problemCount` null,
  // the same «—» the Mods card shows). Never «Ready to play» beside «N mods will stop the game».
  const pillBlockingMods = $derived(problemCount === null ? null : blockingModsCount);

  // The Mods card says only what it knows. `installedStats` is null until THIS profile's counts
  // land (the first read after a start, a profile switch still reading, a failed read): the card
  // shows «—», as its problem and update counts do — never «No mods installed yet», which it
  // said at every start. Everything that needs mods (the localization row and its tour, the
  // Vanilla warning, Export) waits for known counts.
  const noMods = $derived(installedStats?.total === 0);
  const hasMods = $derived((installedStats?.total ?? 0) > 0);
  const enabledMods = $derived(installedStats?.enabled ?? 0);

  const attentionItems = $derived(
    activeInstance
      ? buildAttentionItems({
          mcVersionMissing: activeInstance.mc_version === '',
          missingModsCount,
          blockingModsCount,
          incompatibleCount,
          integrityProblemCount,
          hasModpackUpdate: modpackUpdates.hasUpdate(activeInstance.id),
          hasLogIssue: hasDiagnosisIndicator(),
          logFixAvailable: diagnosisStatus() === 'actionable',
          serverFixAvailable: serverState.anyDiagnosisActionable,
          preflightUnknown,
        })
      : [],
  );

  // The loader text of the Configuration row, rendered by the visible span and
  // spoken by the row's aria-label. One source of truth so the accessible name
  // can never drift from what a sighted user reads.
  const loaderDisplay = $derived(
    activeInstance
      ? displayLoader(activeInstance.loader) +
          (activeInstance.loader_version ? ` ${activeInstance.loader_version}` : '')
      : '',
  );

  // Sticky per-instance "I dismissed the panel" flag (persisted). Stays
  // collapsed until the user restores it via the header triangle, even if the
  // set of warnings changes.
  const attentionCollapsed = $derived(
    activeInstance ? attentionCollapse.isCollapsed(activeInstance.id) : false,
  );

  const searchLine = $derived(activeInstance ? lineFor(bisectState(activeInstance.id)) : null);

  function onAttention(kind: AttentionKind) {
    if (kind === 'log_issue' || kind === 'log_fix') onOpenLogs();
    else if (kind === 'missing_mods') {
      if (activeInstance) openManualDownloads(activeInstance.id);
    } else if (kind === 'modpack_update') onOpenPackDrawer();
    // Both levels of the one problem view (spec §6.2).
    else if (kind === 'mods_blocking' || kind === 'incompatible') onNavInstalled('issues');
    // The dependency panel and «Перепроверить зависимости» both live on the
    // Installed tab, and opening it re-attempts the pre-flight.
    else if (kind === 'preflight_unknown') onNavInstalled();
    else if (kind === 'server_log_fix') onOpenServers();
    else if (kind === 'integrity') onOpenSettings('integrity');
    else onOpenSettings('mc'); // pick_version
  }

  const ERROR_ORDER: ErrorKey[] = ['listAccounts', 'remove', 'instances', 'versions'];

  // Only network-backed errors are worth a Reload button; the rest are local
  // (filesystem) reads with nothing to refetch.
  const RETRYABLE: ErrorKey[] = ['versions'];
</script>

<div class="p-6 flex flex-col gap-4">
  {#each ERROR_ORDER as key (key)}
    {#if errors[key]}
      <p class="text-xs text-danger flex items-center gap-1">
        {errors[key]}
        {#if RETRYABLE.includes(key)}
          <button
            type="button"
            class="btn-tertiary text-xs"
            disabled={versionsRetrying}
            onclick={() => onRetryError(key)}
          >
            {#if versionsRetrying}
              <Spinner size="sm" labelPlacement="right" label={$t('page.overview.errorRetry')} />
            {:else}
              {$t('page.overview.errorRetry')}
            {/if}
          </button>
        {/if}
        <CloseButton
          onClick={() => onDismissError(key)}
          ariaLabel={$t('page.overview.dismissError')}
        />
      </p>
    {/if}
  {/each}

  {#if activeInstance}
    <Landscape />
    <InstanceHeader
      instance={activeInstance}
      {running}
      {installing}
      blockingMods={pillBlockingMods}
      {modsCheckError}
      {attentionCollapsed}
      attentionCount={attentionItems.length}
      onShowAttention={() =>
        activeInstance && attentionCollapse.setCollapsed(activeInstance.id, false)}
    />

    {#if !attentionCollapsed}
      <AttentionPanel
        items={attentionItems}
        onAction={onAttention}
        onDismiss={() => activeInstance && attentionCollapse.setCollapsed(activeInstance.id, true)}
      />
    {/if}

    {#if activeInstance && searchLine}
      {@const id = activeInstance.id}
      <!-- A mod search that is not ended: it holds a copy of the instance, and is easy to forget. -->
      <div
        class="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border border-accent bg-accent-soft px-4 py-2.5 text-sm text-primary"
        data-testid="overview-bisect"
      >
        <Icon name="search" class="shrink-0 text-accent" />
        <span class="min-w-0 flex-1">{$t(searchLine)}</span>
        <button type="button" class="btn-secondary btn-xs" onclick={() => openBisect(id)}>
          {$t('bisect.entry.continue')}
        </button>
      </div>
    {/if}

    <div class="grid gap-3" style="grid-template-columns:repeat(2,minmax(0,1fr));">
      <!--
        Configuration. The card carries no padding of its own: each zone
        button carries it, so the buttons tile the whole card surface and any
        point the user aims at is live. A <button> cannot nest another, so
        "the whole card is clickable" has to be expressed this way.
      -->
      <div
        class="rounded-xl border border-border-subtle bg-surface overflow-hidden flex flex-col"
        data-ui="card"
      >
        <button
          type="button"
          class="card-zone px-3.5 pt-3.5 pb-2 text-[10px] uppercase tracking-wider text-muted"
          aria-label={$t('page.overview.openManageAria')}
          data-testid="overview-config-header"
          onclick={() => onOpenSettings(null)}
        >
          {$t('page.overview.sectionConfiguration')}
        </button>
        <button
          type="button"
          class="card-zone px-3.5 py-1 flex justify-between gap-3 text-sm"
          aria-label={$t('page.overview.editFieldAria', {
            field: $t('page.overview.labelMinecraft'),
            value: activeInstance.mc_version || $t('page.overview.notSet'),
          })}
          data-testid="overview-config-mc"
          onclick={() => onOpenSettings('mc')}
        >
          <span class="text-muted">{$t('page.overview.labelMinecraft')}</span>
          <span class="font-mono">{activeInstance.mc_version || $t('page.overview.notSet')}</span>
        </button>
        <button
          type="button"
          class="card-zone px-3.5 py-1 flex justify-between gap-3 text-sm"
          aria-label={$t('page.overview.editFieldAria', {
            field: $t('page.overview.labelLoader'),
            value: loaderDisplay,
          })}
          data-testid="overview-config-loader"
          onclick={() => onOpenSettings('loader')}
        >
          <span class="text-muted">{$t('page.overview.labelLoader')}</span>
          <span class="font-mono">{loaderDisplay}</span>
        </button>
        <button
          type="button"
          class="card-zone px-3.5 pt-1 pb-3.5 flex justify-between gap-3 text-sm"
          aria-label={$t('page.overview.editFieldAria', {
            field: $t('page.overview.labelMemory'),
            value: `${activeInstance.max_heap_mb} ${$t('format.unit.megabyte')}`,
          })}
          data-testid="overview-config-memory"
          onclick={() => onOpenSettings('memory')}
        >
          <span class="text-muted">{$t('page.overview.labelMemory')}</span>
          <span class="font-mono">{activeInstance.max_heap_mb} {$t('format.unit.megabyte')}</span>
        </button>
      </div>

      <!--
        Mods. Header + body are navigation zones (Installed, or the browser
        when nothing is installed yet); Optimise and Export are real actions
        and stay as buttons in their own row below the clickable surface.

        Only the eyebrow header carries an aria-label — on its own the bare word
        "MODS" is a poor accessible name. The body zones must not: an aria-label
        replaces the content, and their content (the live Total/Enabled/Disabled
        counts, or the empty-state sentence) is what a screen-reader user needs
        to hear.
      -->
      <div
        class="rounded-xl border border-border-subtle bg-surface overflow-hidden flex flex-col"
        data-ui="card"
      >
        <button
          type="button"
          class="card-zone px-3.5 pt-3.5 pb-2 text-[10px] uppercase tracking-wider text-muted"
          aria-label={noMods
            ? $t('page.overview.openBrowseAria')
            : $t('page.overview.openInstalledAria')}
          data-testid="overview-mods-header"
          onclick={() => (noMods ? onNavBrowse() : onNavInstalled())}
        >
          {$t('page.overview.sectionMods')}
        </button>
        {#if noMods}
          <button
            type="button"
            class="card-zone px-3.5 pb-2 text-sm text-muted"
            data-testid="overview-mods-empty"
            onclick={onNavBrowse}
          >
            {$t('page.overview.noModsHint')}
          </button>
        {:else}
          <button
            type="button"
            class="card-zone px-3.5 pb-2 flex gap-4 text-sm"
            data-testid="overview-mods-stats"
            onclick={() => onNavInstalled()}
          >
            <span
              >{$t('page.overview.statsTotal')}
              <span class="font-medium text-secondary">{installedStats?.total ?? '—'}</span></span
            >
            <span
              >{$t('page.overview.statsEnabled')}
              <span class="font-medium {installedStats ? 'text-success' : 'text-secondary'}"
                >{installedStats?.enabled ?? '—'}</span
              ></span
            >
            <span
              >{$t('page.overview.statsDisabled')}
              <span class="font-medium text-secondary">{installedStats?.disabled ?? '—'}</span
              ></span
            >
          </button>
          <!-- Problems and updates (spec §6.2): the one problem model's count —
               red while a mod stops the game, amber for «may not work» — and the
               persisted update check. "—" is "not known yet", never a reassuring
               0. Opens the Issues view only when there is something in it. -->
          <button
            type="button"
            class="card-zone px-3.5 pb-2 flex gap-4 text-sm"
            data-testid="overview-mods-health"
            onclick={() => onNavInstalled((problemCount ?? 0) > 0 ? 'issues' : undefined)}
          >
            <span
              >{$t('page.overview.statsProblems')}
              <span
                class="font-medium {(problemCount ?? 0) === 0
                  ? 'text-secondary'
                  : blockingModsCount > 0
                    ? 'text-danger'
                    : 'text-warning-text'}">{problemCount ?? '—'}</span
              ></span
            >
            <span
              >{$t('page.overview.statsUpdates')}
              <span class="font-medium {updateCount ? 'text-warning-text' : 'text-secondary'}"
                >{updateCount ?? '—'}</span
              ></span
            >
          </button>
        {/if}
        {#if activeInstance?.loader === 'vanilla' && enabledMods > 0}
          <!-- Instance-level condition (spec D9): Vanilla loads no mods at
               all, and per-jar verdicts correctly stay silent on it — so the
               card says it outright. Click-through to the Installed tab,
               which carries the same banner. -->
          <button
            type="button"
            class="card-zone px-3.5 pb-2 text-left text-sm text-warning-text"
            data-testid="overview-vanilla-mods-warning"
            onclick={() => onNavInstalled()}
          >
            {$t('instance.integrity.vanillaModsWarning', { count: enabledMods })}
          </button>
        {/if}
        <!-- Translation coverage. A third card-zone row rather than a fourth
             Overview card: localization is a property of the mods, and this
             card is already a stack of zones. -->
        {#if hasMods}
          <button
            type="button"
            class="card-zone px-3.5 pb-2 flex justify-between gap-3 text-sm"
            data-testid="overview-localization"
            data-tour-ctx="overview-l10n"
            onclick={onOpenLocalization}
          >
            <span>{$t('page.overview.localization', { lang: l10nLang })}</span>
            <span class="flex items-center gap-2">
              <span class="font-medium text-secondary"
                >{l10nPercent === null || l10nPercent === undefined
                  ? '—'
                  : $t('page.overview.localizationValue', { percent: l10nPercent })}</span
              >
              <!-- The percent says how much is translated; this says whether any
                   of it is actually live in this instance. Amber because it is a
                   standing "you are missing something", not an error. -->
              {#if l10nBadge}
                <StatusBadge variant="warning" testid="l10n-badge"
                  >{$t(
                    l10nBadge === 'outdated'
                      ? 'instance.l10n.targets.stateOutdated'
                      : 'instance.l10n.targets.stateNotApplied',
                  )}</StatusBadge
                >
              {/if}
            </span>
          </button>
        {/if}
        <div class="px-3.5 pt-1 pb-3.5 flex flex-wrap gap-2">
          {#if enabledMods >= 1}
            <button type="button" class="btn-secondary btn-sm" onclick={onExport}>
              {$t('page.overview.exportModpack')}
            </button>
          {/if}
          <!-- One-click Optimise: install a curated performance-mod set. Disabled
               on vanilla (no loader to run the mods). §5: the reason rides a
               wrapping <span> with `describe: false`, because a disabled button
               fires no pointer events and `title=` is banned. The span is
               focusable only while vanilla, so the explanation is reachable by
               keyboard. Same shape as WorldDatapacks.svelte.

               Note the tooltip is deliberately keyed on the LOADER only, not on
               `optimiseResolving`: a resolving button is busy, not blocked, and
               a hover card saying "add a mod loader" while the curated set is
               being resolved would be a false statement. -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <span
            class="inline-flex"
            tabindex={activeInstance.loader === 'vanilla' ? 0 : undefined}
            use:tooltip={{
              text: activeInstance.loader === 'vanilla' ? $t('optimise.vanillaTooltip') : '',
              describe: false,
            }}
          >
            <button
              type="button"
              class="btn-secondary btn-sm"
              disabled={activeInstance.loader === 'vanilla' || optimiseResolving}
              data-testid="optimise-btn"
              onclick={onOptimise}
            >
              {optimiseResolving ? $t('optimise.resolving') : $t('optimise.button')}
            </button>
          </span>
        </div>
      </div>

      <!-- Modpack (pack instances only, full width) -->
      {#if activeInstance.mrpack_name}
        <div style="grid-column:1 / -1;">
          <ModpackCard
            instance={activeInstance}
            onOpenPack={onOpenPackDrawer}
            onUpdated={onPackUpdated}
          />
        </div>
      {/if}

      <PlayWithFriendCard
        instanceId={activeInstance.id}
        refresh={[
          friendRefresh,
          activeInstance.mc_version,
          activeInstance.loader,
          activeInstance.loader_version,
        ].join(' ')}
        onOpen={onPlayWithFriend}
      />

      <!-- Playtime -->
      <div
        class="rounded-xl border border-border-subtle bg-surface p-3.5 flex flex-col gap-2"
        data-ui="card"
        data-testid="overview-playtime"
      >
        <div class="text-[10px] uppercase tracking-wider text-muted">
          {$t('page.overview.sectionPlaytime')}
        </div>
        {#if playtime.last_session_unix_ms == null}
          <p class="text-sm text-muted">{$t('page.overview.notYetPlayed')}</p>
        {:else}
          <div class="text-sm">
            {$t('page.overview.playtimeTotal')}
            <span class="font-medium text-primary"
              >{formatDuration($t, playtime.total_seconds)}</span
            >
            · <span>{$t('page.overview.playtimeSession', { count: playtime.session_count })}</span>
          </div>
          <p class="text-xs text-muted">
            {$t('page.overview.playtimeLastSession', {
              duration: formatDuration($t, playtime.last_session_seconds),
              when: relativeTime($t, playtime.last_session_unix_ms),
            })}
          </p>
        {/if}
      </div>

      <!--
        Integrity. One zone for the whole card in all three states — the repair
        action itself lives in IntegritySection on the Settings tab, and unhealthy
        instances are additionally surfaced by AttentionPanel. Children are
        <span>s: a <button> may only contain phrasing content.

        Deliberately no aria-label: the heading plus the current status is the
        accessible name, so all three states stay audible. A fixed label would
        have announced "check integrity" even on a healthy, already-checked
        instance.
      -->
      <button
        type="button"
        class="card-zone rounded-xl border border-border-subtle bg-surface p-3.5 flex flex-col items-start gap-2"
        data-ui="card"
        data-testid="overview-integrity"
        onclick={() => onOpenSettings('integrity')}
      >
        <span class="text-[10px] uppercase tracking-wider text-muted">
          {$t('instance.integrity.heading')}
        </span>
        {#if !activeInstance.integrity || isIntegrityStale(activeInstance.integrity)}
          <span class="text-sm text-muted">{$t('instance.integrity.statusNotChecked')}</span>
        {:else if activeInstance.integrity.healthy}
          <span class="text-sm text-success flex items-center gap-1.5">
            <Icon name="success" />
            {$t('instance.integrity.statusOk')}
          </span>
          {#if activeInstance.integrity.checked_unix_ms}
            <span class="text-xs text-muted">
              {$t('instance.integrity.checkedAt', {
                date: formatDateTime($locale, activeInstance.integrity.checked_unix_ms),
              })}
            </span>
          {/if}
        {:else if integritySummary?.state === 'notes'}
          <span
            class="text-sm text-secondary flex items-center gap-1.5"
            data-testid="overview-integrity-notes"
          >
            <Icon name="info" />
            {$t(
              activeInstance.integrity.forge_installer
                ? 'instance.integrity.statusForgeUnchecked'
                : 'instance.integrity.statusNoDamage',
            )}
          </span>
        {:else}
          <span class="text-sm text-warning-text flex items-center gap-1.5">
            <Icon name="warning" class="text-warning-text" />
            {$t('instance.integrity.statusProblems', {
              count: activeInstance.integrity.problem_count,
            })}
          </span>
        {/if}
      </button>
    </div>

    <!-- Footer notices: install/mods errors + last exit code -->
    {#if installError || modsError || (exited && !running)}
      <div class="flex flex-col gap-1">
        {#if installError && javaProblem && activeInstance}
          <JavaRescuePanel
            problem={javaProblem}
            message={installError}
            instanceId={activeInstance.id}
            followsSettings={activeInstance.java === null}
            {onJavaSaved}
            {onRuntimeReady}
            onProblem={onJavaProblem}
            onDismiss={onDismissInstallError}
          />
        {:else if installError}
          <span class="text-xs text-danger flex items-center gap-1">
            {installError}
            {#if javaUnusableOrigin}
              {@const origin = javaUnusableOrigin}
              <button
                type="button"
                class="btn-secondary btn-xs flex-shrink-0"
                data-testid="overview-choose-java"
                onclick={() => onChooseJava(origin)}>{$t('page.overview.chooseJava')}</button
              >
            {/if}
            <CloseButton
              onClick={onDismissInstallError}
              ariaLabel={$t('page.overview.dismissError')}
            />
          </span>
        {/if}
        {#if modsError}
          <span class="text-xs text-danger flex items-center gap-1">
            {modsError}
            <CloseButton
              onClick={onDismissModsError}
              ariaLabel={$t('page.overview.dismissError')}
            />
          </span>
        {/if}
        {#if exited && !running}
          {@const status = classifyExit(exited)}
          <span class="text-xs text-secondary">
            {#if status.kind === 'stopped'}
              {$t('page.overview.statusStopped')}
            {:else if status.kind === 'clean'}
              {$t('page.overview.statusClean')}
            {:else}
              {$t('page.overview.statusExited', { code: status.code })}
            {/if}
          </span>
          {#if status.kind === 'crashed' && activeInstance && !searchLine && (installedStats?.enabled ?? 0) > 0}
            {@const id = activeInstance.id}
            <button
              type="button"
              class="btn-secondary btn-xs self-start"
              data-testid="overview-find-breaking"
              onclick={() => openBisect(id)}>{$t('bisect.entry.find')}</button
            >
          {/if}
        {/if}
      </div>
    {/if}
  {:else}
    <p class="text-sm text-muted">{$t('page.overview.noInstanceSelected')}</p>
  {/if}
</div>

{#if activeInstance && serversUi.mode === 'client' && !screenOwnedElsewhere() && hasMods}
  <!-- REACTIVE !screenOwnedElsewhere() gate, unlike every other tour host:
       Overview is the default tab, mounted at startup racing initOnboarding,
       so the mount-time deferral alone cannot sequence this tour after the
       main one. With the reactive gate the block unmounts while the main tour
       (or the post-update changelog dialog, which arrives at the same startup
       moment and would otherwise be painted under this tour's dim) owns the
       screen — no burn, because ContextualTour's destroy guard consults the
       same predicate — and remounts fresh when it is free again, which is what
       makes "overview fires after the main tour" true. The mode gate matters too:
       in servers mode this panel is class:hidden, and a tour activating
       inside display:none would take the top of the layer stack invisibly and
       be burned unseen by the first Escape. The last two conjuncts are the
       anchor's own render conditions: with no instance selected, or none of
       its mods installed, the localization row is not in the DOM, and an
       anchorless step degrades to a full-screen dim with a centred popover
       about a row the user cannot see — then burns itself on "Got it". -->
  <ContextualTour id="overview" steps={OVERVIEW_STEPS} />
{/if}
