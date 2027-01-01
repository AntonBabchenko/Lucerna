<script lang="ts">
  // A profile's mods against an own server's: compares, shows the list and
  // applies what is ticked. Used by the Logs banner after a refusal and by the
  // dialog on the server's Connection card.
  import { untrack } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';
  import { t } from '$lib/i18n';
  import { commands, type ServerComparison } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import { displayLoader } from '$lib/instances/loader-display';
  import { displayCore } from '$lib/servers/core-display';
  import { anyGameRuns, deferOrRunRepair, isDeferred } from '$lib/logs/deferred-repairs.svelte';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import ServerCompareList from './ServerCompareList.svelte';
  import { hasDifference, initialSelection, onlyExtra, toChange } from './selection';

  let {
    instanceId,
    instanceName,
    serverId,
    logPath = null,
    onCancel,
    onApplied,
    onCompared,
    onBusy,
  }: {
    instanceId: string;
    instanceName: string;
    serverId: string;
    /** The log of a refused join: the mods it names are marked. */
    logPath?: string | null;
    onCancel: () => void;
    /** The change went through now (not queued for after the game). */
    onApplied?: () => void;
    /** Whether the two sides differ, each time they are compared. */
    onCompared?: (differs: boolean) => void;
    onBusy?: (busy: boolean) => void;
  } = $props();

  let comparison = $state<ServerComparison | null>(null);
  let failure = $state<string | null>(null);
  let loading = $state(true);
  let applying = $state(false);
  const picked = new SvelteSet<string>();
  let ticket = 0;

  async function load() {
    const mine = ++ticket;
    loading = true;
    failure = null;
    const res = await commands.serverCompareMods(instanceId, serverId, logPath);
    if (mine !== ticket) return;
    loading = false;
    picked.clear();
    if (res.status === 'error') {
      comparison = null;
      failure = formatError(res.error);
      return;
    }
    comparison = res.data;
    const r = res.data.result;
    if (r.kind === 'compared') {
      for (const key of initialSelection(r.difference)) picked.add(key);
    }
    onCompared?.(r.kind !== 'compared' || hasDifference(r.difference));
  }

  $effect(() => {
    void [instanceId, serverId, logPath];
    untrack(() => {
      comparison = null;
      void load();
    });
  });

  const result = $derived(comparison?.result ?? null);
  const queueKey = $derived(`server:${serverId}`);
  const queued = $derived(isDeferred(instanceId, queueKey));

  // The queued change is through, or failed: either way the mods may differ now.
  let waited = false;
  $effect(() => {
    if (queued) waited = true;
    else if (waited) {
      waited = false;
      untrack(() => void load());
    }
  });

  async function apply() {
    if (result?.kind !== 'compared' || applying) return;
    const change = toChange(result.difference, picked);
    applying = true;
    onBusy?.(true);
    try {
      const { deferred, ok } = await deferOrRunRepair(await anyGameRuns(), {
        instanceId,
        sha1: queueKey,
        label: instanceName,
        choice: { kind: 'match_server', server_id: serverId, change },
      });
      if (deferred) return;
      // Also after a failure: the mods may have changed since they were compared.
      await load();
      if (ok) onApplied?.();
    } finally {
      applying = false;
      onBusy?.(false);
    }
  }
</script>

{#snippet cancel()}
  <button
    type="button"
    class="btn-secondary btn-sm"
    data-testid="compare-cancel"
    disabled={applying}
    onclick={onCancel}
  >
    {$t('common.cancel')}
  </button>
{/snippet}

{#if queued}
  <p class="text-sm text-primary" role="status" data-testid="compare-queued">
    {$t('servers.compare.queued')}
  </p>
{:else if result === null && loading}
  <p class="flex items-center gap-2 text-sm text-muted" role="status">
    <Spinner size="sm" />{$t('servers.compare.loading')}
  </p>
{:else if failure !== null}
  <StatusMessage
    tone="danger"
    dataTestid="compare-failed"
    message={$t('servers.compare.failed', { error: failure })}
  />
  <button type="button" class="btn-secondary btn-sm mt-2" onclick={() => void load()}>
    {$t('servers.compare.retry')}
  </button>
{:else if result?.kind === 'other_platform'}
  <p class="text-sm text-primary" data-testid="compare-other-platform">
    {$t('servers.compare.otherPlatform', {
      serverMc: result.server_mc,
      serverLoader: displayCore(result.server_loader),
      profileMc: result.profile_mc,
      profileLoader: displayLoader(result.profile_loader),
    })}
  </p>
{:else if result?.kind === 'compared'}
  {#if onlyExtra(result.difference)}
    <p class="mb-2 text-sm text-primary" role="status" data-testid="compare-only-extra">
      {$t('servers.compare.onlyExtra')}
    </p>
  {/if}
  {#if hasDifference(result.difference)}
    <ServerCompareList
      difference={result.difference}
      {picked}
      disabled={applying}
      onToggle={(key) => (picked.has(key) ? picked.delete(key) : picked.add(key))}
    />
  {:else}
    <p class="text-sm text-primary" role="status" data-testid="compare-same">
      {logPath === null ? $t('servers.compare.same') : $t('servers.compare.sameAfterRefusal')}
    </p>
  {/if}
  {#if result.difference.unread.length > 0}
    <p class="mt-2 break-words text-xs text-warning-text" data-testid="compare-unread">
      {$t('servers.compare.unread', { names: result.difference.unread.join(', ') })}
    </p>
  {/if}
  {#if hasDifference(result.difference)}
    <div class="mt-3 flex items-center gap-2">
      <BusyButton
        class="btn-primary btn-sm whitespace-nowrap"
        busy={applying}
        disabled={picked.size === 0}
        data-testid="compare-fix"
        onclick={() => void apply()}
      >
        {$t('servers.compare.fix', { count: picked.size })}
      </BusyButton>
      {@render cancel()}
      <p class="ml-2 text-xs text-muted">{$t('servers.compare.note')}</p>
    </div>
  {/if}
{/if}
