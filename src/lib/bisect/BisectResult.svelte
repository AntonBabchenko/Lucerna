<script lang="ts">
  // The result of a mod search. Nothing in the instance changes without a click here: «Turn off»
  // goes through the same guarded flow as the mod list (mod-ops asks about mods that need it).
  import { t } from '$lib/i18n';
  import {
    type BisectMod,
    type BisectView,
    commands,
    type EndView,
    events,
  } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import { listenUntilDestroyed } from '$lib/ipc/listen';
  import { disableMods } from '$lib/mods/mod-ops.svelte';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import { type ResultRow, resultView } from './bisect-view';

  let {
    instanceId,
    instanceName,
    search,
    end,
    busy,
    onAskPartner,
    onRepeatFirst,
    onStartOver,
    onShowMod,
  }: {
    instanceId: string;
    instanceName: string | null;
    search: BisectView;
    end: EndView;
    busy: boolean;
    onAskPartner: () => void;
    onRepeatFirst: () => void;
    onStartOver: () => void;
    /** null: the mod list on screen belongs to another instance. */
    onShowMod: ((mod: BisectMod) => void) | null;
  } = $props();

  const view = $derived(resultView(end, search.always_on ?? 0));

  // The mods as they are in the instance now: the result outlives an update or a removal.
  let enabled = $state<Map<string, boolean> | null>(null);
  let listError = $state<string | null>(null);
  let seq = 0;
  async function loadMods(): Promise<void> {
    const mine = ++seq;
    const r = await commands.modsListInstalled(instanceId);
    if (mine !== seq) return;
    if (r.status === 'ok') {
      enabled = new Map(r.data.map((m) => [m.sha1, m.enabled]));
      listError = null;
    } else {
      enabled = null;
      listError = formatError(r.error);
    }
  }
  void loadMods();
  const mine = (e: { payload: { instance_id: string } }) => {
    if (e.payload.instance_id === instanceId) void loadMods();
  };
  listenUntilDestroyed([
    events.modToggle.listen(mine),
    events.modInstalled.listen(mine),
    events.modUninstalled.listen(mine),
  ]);

  let turning = $state<string | null>(null);
  const keyOf = (row: ResultRow) => row.mods.map((m) => m.sha1).join(' ');
  const stillOn = (row: ResultRow) => row.mods.filter((m) => enabled?.get(m.sha1) === true);

  async function turnOff(row: ResultRow): Promise<void> {
    const targets = stillOn(row).map((m) => ({ sha1: m.sha1, name: m.name }));
    if (turning !== null || targets.length === 0) return;
    turning = keyOf(row);
    try {
      await disableMods({ instanceId, profileName: instanceName }, targets, {
        bulk: targets.length > 1,
      });
      await loadMods();
    } finally {
      turning = null;
    }
  }

  const stateOf = (m: BisectMod): 'on' | 'off' | 'gone' | 'unknown' => {
    if (enabled === null) return 'unknown';
    const on = enabled.get(m.sha1);
    return on === undefined ? 'gone' : on ? 'on' : 'off';
  };
</script>

<div class="flex flex-col gap-1" data-testid="bisect-result">
  <p class="font-semibold text-primary">{$t(view.title)}</p>
  {#each view.lines as line (line.key + JSON.stringify(line.values ?? {}))}
    <p class="break-words text-sm text-secondary">{$t(line.key, line.values)}</p>
  {/each}
</div>

{#if view.rows.length > 0}
  <ul class="flex max-h-72 flex-col gap-2 overflow-y-auto">
    {#each view.rows as row (keyOf(row))}
      {@const on = stillOn(row)}
      <li
        class="flex flex-col gap-2 rounded-[var(--radius-lg)] border border-border-subtle bg-subtle p-3"
        data-testid="bisect-row"
      >
        {#each row.mods as m (m.sha1)}
          {@const s = stateOf(m)}
          <div class="flex items-center gap-2">
            <div class="min-w-0 flex-1">
              <p class="truncate text-sm font-medium text-primary">{m.name}</p>
              <p class="truncate text-xs text-muted">{m.version ?? m.filename}</p>
            </div>
            {#if s === 'off'}
              <span class="shrink-0 text-xs text-success">{$t('bisect.result.off')}</span>
            {:else if s === 'gone'}
              <span class="shrink-0 text-xs text-muted">{$t('bisect.result.gone')}</span>
            {/if}
            {#if onShowMod && (s === 'on' || s === 'off')}
              <button
                type="button"
                class="btn-secondary btn-xs shrink-0"
                onclick={() => onShowMod(m)}
                aria-label={$t('bisect.result.showAria', { mod: m.name })}
                >{$t('bisect.result.show')}</button
              >
            {/if}
          </div>
        {/each}
        {#if row.canTurnOff && on.length > 0}
          <div>
            <BusyButton
              busy={turning === keyOf(row)}
              disabled={turning !== null}
              class={row.primary ? 'btn-primary btn-sm' : 'btn-secondary btn-sm'}
              onclick={() => void turnOff(row)}
              data-testid="bisect-turn-off"
            >
              {row.mods.length > 1
                ? $t('bisect.result.turnOffAll', { count: on.length })
                : $t('bisect.result.turnOff', { mod: row.mods[0]?.name ?? '' })}
            </BusyButton>
          </div>
        {/if}
      </li>
    {/each}
  </ul>
{/if}
{#if view.rows.length > 0 && enabled === null && listError === null}
  <Spinner size="sm" labelPlacement="right" label={$t('common.loading')} class="text-secondary" />
{/if}
<StatusMessage message={listError} tone="warning" />

{#if end.kind === 'found' && end.partner_launches !== null}
  <div class="flex flex-col items-start gap-2 text-sm text-secondary">
    <p>{$t('bisect.result.partnerOffer', { count: end.partner_launches })}</p>
    <BusyButton
      {busy}
      class="btn-secondary btn-sm"
      onclick={onAskPartner}
      data-testid="bisect-ask-partner">{$t('bisect.result.askPartner')}</BusyButton
    >
  </div>
{/if}
{#if end.kind === 'not_reproduced'}
  <div class="flex flex-wrap gap-2">
    <BusyButton
      {busy}
      class="btn-primary btn-sm"
      onclick={onRepeatFirst}
      data-testid="bisect-repeat">{$t('bisect.question.again')}</BusyButton
    >
    <BusyButton
      {busy}
      class="btn-secondary btn-sm"
      onclick={onStartOver}
      data-testid="bisect-start-over">{$t('bisect.result.startOver')}</BusyButton
    >
  </div>
{/if}
