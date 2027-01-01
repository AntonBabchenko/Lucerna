<script lang="ts">
  import { t } from '$lib/i18n';
  import { untrack } from 'svelte';
  import {
    commands,
    type LoaderKind,
    type RepairChoice,
    type RepairPlan,
    type ServerRefusal,
  } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import { DIAGNOSIS_COPY } from '$lib/logs/diagnosis-copy';
  import {
    diagnosisStatus,
    latestDiagnosis,
    refreshDiagnosis,
  } from '$lib/logs/log-diagnosis.svelte';
  import { enqueueRepair } from '$lib/logs/repair-ops.svelte';
  import { deferOrRunRepair } from '$lib/logs/deferred-repairs.svelte';
  import RepairConfirmCard from '$lib/logs/RepairConfirmCard.svelte';
  import RefusedModsCard from '$lib/logs/RefusedModsCard.svelte';
  import FixModRepairCard from '$lib/logs/FixModRepairCard.svelte';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import Banner from '$lib/ui/Banner.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import ServerCompare from '$lib/servers/compare/ServerCompare.svelte';
  import { diagnosisDismiss } from '$lib/ui/diagnosis-dismiss.svelte';
  import { logDiagnosisSignature } from '$lib/logs/log-diagnosis-view';

  let {
    instanceId,
    instanceName,
    mcVersion,
    loader,
    gameRunning = false,
    onSearchAddons = () => {},
  }: {
    instanceId: string | null;
    instanceName: string | null;
    mcVersion: string | null;
    loader: LoaderKind | null;
    gameRunning?: boolean;
    /** Look for a mod by name in Add-ons (the Logs window closes for it). */
    onSearchAddons?: (query: string) => void;
  } = $props();

  const status = $derived(diagnosisStatus());
  const diag = $derived(latestDiagnosis()?.diagnosis ?? null);
  const copy = $derived(diag ? DIAGNOSIS_COPY[diag.pattern_id] : undefined);

  // Dismissal ("I know about this problem"), keyed by the log signature so a
  // different diagnosis resurfaces on its own; the restore badge in LogsPopover
  // brings the same one back.
  const signature = $derived(logDiagnosisSignature(latestDiagnosis()));
  const dismissed = $derived(
    instanceId !== null &&
      signature !== null &&
      diagnosisDismiss.isDismissed(`log:${instanceId}`, signature),
  );

  // A server refused the player over mods: there is no one plan to confirm, the
  // banner itself lists what differs.
  const refusalPath = $derived(
    diag?.repair === 'match_server_mods' ? (latestDiagnosis()?.path ?? null) : null,
  );
  let refusal = $state<ServerRefusal | null>(null);
  let refusalError = $state<string | null>(null);
  let refusalTicket = 0;
  // An own server whose mods turned out to match: the headline must not say otherwise.
  let sidesMatch = $state(false);
  const ownServer = $derived(refusalPath === null ? null : (refusal?.own_server ?? null));

  async function loadRefusal(id: string, path: string) {
    const mine = ++refusalTicket;
    refusal = null;
    refusalError = null;
    sidesMatch = false;
    const res = await commands.readServerRefusal(id, path);
    if (mine !== refusalTicket) return;
    if (res.status === 'error') refusalError = formatError(res.error);
    // No refusal in it any more: the log was rewritten since it was diagnosed.
    else refusal = res.data ?? { own_server: null, mods: [] };
  }

  $effect(() => {
    // The signature: the same file with another refusal in it is another list.
    void signature;
    const id = instanceId;
    const path = refusalPath;
    if (id === null || path === null) return;
    untrack(() => void loadRefusal(id, path));
  });

  const title = $derived.by(() => {
    if (ownServer !== null && !sidesMatch)
      return $t('servers.compare.bannerTitle', { server: ownServer.name });
    return copy ? $t(copy.title) : (diag?.title ?? '');
  });

  function dismiss() {
    if (instanceId && signature) diagnosisDismiss.dismiss(`log:${instanceId}`, signature);
  }

  let repairPlan = $state<RepairPlan | null>(null);
  let repairLoading = $state(false);
  let repairUnavailable = $state(false);
  let repairApplying = $state(false);

  async function startRepair() {
    const path = latestDiagnosis()?.path;
    if (!instanceId || !path) return;
    repairLoading = true;
    repairUnavailable = false;
    repairPlan = null;
    const res = await commands.buildRepairPlan(instanceId, path);
    repairLoading = false;
    if (res.status === 'ok' && res.data) {
      repairPlan = res.data;
    } else {
      repairUnavailable = true;
    }
  }

  async function applyRepair(choice: RepairChoice) {
    if (!instanceId) return;
    repairApplying = true;
    try {
      if (gameRunning) {
        await deferOrRunRepair(true, {
          instanceId,
          sha1: null,
          label: instanceName ?? instanceId,
          choice,
        });
      } else {
        await enqueueRepair(instanceId, instanceName ?? instanceId, choice);
      }
    } finally {
      repairApplying = false;
      repairPlan = null;
      await refreshDiagnosis(instanceId);
    }
  }
</script>

{#if (status === 'actionable' || status === 'advisory') && diag && !dismissed}
  <!-- role="alert" so screen-reader users hear the diagnosis when it appears
       (it renders conditionally after a run, not on mount) — matches the server
       banner. -->
  <Banner
    {title}
    icon="warning"
    role="alert"
    class="mb-3"
    dataTestid="log-diagnosis-banner"
    dataTourCtx="logs-diagnosis"
    dismissTestid="log-diagnosis-dismiss"
    onDismiss={dismiss}
  >
    {#if ownServer === null}
      <p class="mt-1 text-sm">{copy ? $t(copy.explanation) : diag.explanation}</p>
    {:else if !sidesMatch}
      <p class="mt-1 text-sm">{$t('servers.compare.bannerText')}</p>
    {/if}
    {#if refusalPath === null}
      <p class="mt-1 text-sm">
        <span class="font-semibold">{$t('logs.diagnosis.whatToTry')}</span>
        {copy ? $t(copy.recommendation) : diag.recommendation}
      </p>
    {/if}

    {#if refusalPath !== null && instanceId && mcVersion && loader}
      <div class="mt-2">
        {#if refusalError !== null}
          <StatusMessage
            tone="danger"
            message={$t('logs.repair.refusedMods.readFailed', { error: refusalError })}
          />
          <button
            type="button"
            class="btn-secondary btn-sm mt-2"
            onclick={() => instanceId && refusalPath && void loadRefusal(instanceId, refusalPath)}
          >
            {$t('logs.repair.refusedMods.retry')}
          </button>
        {:else if refusal === null}
          <p class="flex items-center gap-2 text-sm text-muted">
            <Spinner size="sm" />{$t('logs.repair.refusedMods.checking')}
          </p>
        {:else if ownServer !== null}
          <ServerCompare
            {instanceId}
            instanceName={instanceName ?? instanceId}
            serverId={ownServer.id}
            logPath={refusalPath}
            onCancel={dismiss}
            onCompared={(differs) => (sidesMatch = !differs)}
            onApplied={() => void refreshDiagnosis(instanceId)}
          />
        {:else}
          <RefusedModsCard
            mods={refusal.mods}
            {instanceId}
            {mcVersion}
            {loader}
            {gameRunning}
            onSearch={onSearchAddons}
          />
        {/if}
      </div>
    {:else if status === 'actionable'}
      {#if repairPlan && repairPlan.kind === 'install_fix_mod'}
        <FixModRepairCard
          plan={repairPlan}
          busy={repairApplying}
          onConfirm={applyRepair}
          onCancel={() => (repairPlan = null)}
        />
      {:else if repairPlan}
        <RepairConfirmCard
          plan={repairPlan}
          busy={repairApplying}
          onConfirm={applyRepair}
          onCancel={() => (repairPlan = null)}
        />
      {:else}
        <BusyButton
          type="button"
          class="btn-primary btn-sm mt-2"
          data-testid="diagnosis-fix"
          busy={repairLoading}
          onclick={startRepair}
        >
          {repairLoading ? $t('logs.repair.checking') : $t('logs.repair.fixThis')}
        </BusyButton>
        {#if repairUnavailable}
          <p class="mt-2 text-xs text-secondary">{$t('logs.repair.unavailable')}</p>
        {/if}
      {/if}
    {/if}
  </Banner>
{/if}
