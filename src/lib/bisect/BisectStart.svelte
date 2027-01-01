<script lang="ts">
  // The first screen of a mod search: what goes wrong, where it shows, and what the search will
  // take. Nothing is copied before «Start».
  import { formatSize } from '$lib/format/size';
  import { t } from '$lib/i18n';
  import { type BisectPreview, commands, type Symptom, type World } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import {
    diagnosisForInstance,
    diagnosisStatus,
    latestDiagnosis,
  } from '$lib/logs/log-diagnosis.svelte';
  import Banner from '$lib/ui/Banner.svelte';
  import { untrack } from 'svelte';
  import { refusedStart } from './bisect.svelte';
  import Select from '$lib/ui/Select.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';

  let {
    instanceId,
    error,
    onStart,
    onClose,
    onOpenLogs,
  }: {
    instanceId: string;
    error: string | null;
    onStart: (symptom: Symptom, world: string | null) => void;
    onClose: () => void;
    onOpenLogs: () => void;
  } = $props();

  const refused = untrack(() => refusedStart(instanceId));
  let symptom = $state<Symptom>(refused?.symptom ?? 'crash');
  let where = $state<'anywhere' | 'world'>(refused?.world ? 'world' : 'anywhere');
  let picked = $state<string | null>(refused?.world ?? null);
  let worlds = $state<World[] | null>(null);
  let worldsError = $state<string | null>(null);
  let preview = $state<BisectPreview | null>(null);
  let previewError = $state<string | null>(null);

  const world = $derived(where === 'world' ? picked : null);

  async function loadWorlds(): Promise<void> {
    const r = await commands.listWorlds(instanceId);
    if (r.status === 'error') {
      worldsError = formatError(r.error);
      return;
    }
    worlds = [...r.data].sort((a, b) => (b.modified_unix_ms ?? 0) - (a.modified_unix_ms ?? 0));
    if (!worlds.some((w) => w.folder_name === picked)) picked = worlds[0]?.folder_name ?? null;
  }
  void loadWorlds();

  // A slow answer for a world picked earlier must not land over the one picked now.
  let seq = 0;
  async function loadPreview(of: string | null): Promise<void> {
    const mine = ++seq;
    preview = null;
    previewError = null;
    const r = await commands.bisectPreview(instanceId, of);
    if (mine !== seq) return;
    if (r.status === 'ok') preview = r.data;
    else previewError = formatError(r.error);
  }
  $effect(() => {
    void loadPreview(world);
  });

  const worldOptions = $derived(
    (worlds ?? []).map((w) => {
      const size = formatSize($t, w.size_bytes);
      return { value: w.folder_name, label: size ? `${w.folder_name} (${size})` : w.folder_name };
    }),
  );
  const noRoom = $derived(
    preview !== null &&
      preview.free_bytes !== null &&
      preview.needed_bytes !== null &&
      preview.free_bytes < preview.needed_bytes,
  );
  const blocked = $derived.by(() => {
    if (preview === null) return null;
    if (preview.mods === 0) return $t('bisect.start.noMods');
    if (noRoom) {
      return $t('bisect.start.noRoom', {
        needed: formatSize($t, preview.needed_bytes),
        free: formatSize($t, preview.free_bytes) || '0',
      });
    }
    return null;
  });
  const canStart = $derived(
    preview !== null && blocked === null && (where === 'anywhere' || picked !== null),
  );

  // A known cause is quicker than a search; out of memory, a search would only name whichever mod
  // tipped it over.
  const known = $derived.by(() => {
    if (diagnosisForInstance() !== instanceId) return null;
    const id = latestDiagnosis()?.diagnosis?.pattern_id ?? '';
    if (id === 'out-of-memory' || id.startsWith('oom-')) return 'bisect.start.knownMemory';
    return diagnosisStatus() === 'actionable' ? 'bisect.start.knownFix' : null;
  });

  function start(): void {
    if (canStart) onStart(symptom, world);
  }
</script>

{#if known}
  <Banner tone="warning" icon="wrench" role="note" dataTestid="bisect-known-cause">
    <p class="text-sm text-warning-text">{$t(known)}</p>
    <button
      type="button"
      class="btn-warning-soft btn-sm mt-2"
      onclick={onOpenLogs}
      data-testid="bisect-open-logs">{$t('bisect.start.openLogs')}</button
    >
  </Banner>
{/if}

<p class="text-sm text-secondary">{$t('bisect.start.intro')}</p>

<fieldset class="flex flex-col gap-1">
  <legend class="mb-1 text-sm font-medium text-secondary">{$t('bisect.start.symptom')}</legend>
  <label class="flex cursor-pointer items-center gap-2 text-sm text-primary">
    <input
      type="radio"
      name="bisect-symptom"
      value="crash"
      bind:group={symptom}
      data-testid="bisect-symptom-crash"
    />
    {$t('bisect.start.crash')}
  </label>
  <label class="flex cursor-pointer items-center gap-2 text-sm text-primary">
    <input
      type="radio"
      name="bisect-symptom"
      value="misbehaves"
      bind:group={symptom}
      data-testid="bisect-symptom-misbehaves"
    />
    {$t('bisect.start.misbehaves')}
  </label>
</fieldset>

<fieldset class="flex flex-col gap-1">
  <legend class="mb-1 text-sm font-medium text-secondary">{$t('bisect.start.where')}</legend>
  <label class="flex cursor-pointer items-center gap-2 text-sm text-primary">
    <input
      type="radio"
      name="bisect-where"
      value="anywhere"
      bind:group={where}
      data-testid="bisect-where-anywhere"
    />
    {$t('bisect.start.anywhere')}
  </label>
  <label
    class="flex items-center gap-2 text-sm {worldOptions.length === 0
      ? 'text-muted'
      : 'cursor-pointer text-primary'}"
  >
    <input
      type="radio"
      name="bisect-where"
      value="world"
      bind:group={where}
      disabled={worldOptions.length === 0}
      data-testid="bisect-where-world"
    />
    {worlds !== null && worlds.length === 0
      ? $t('bisect.start.noWorlds')
      : $t('bisect.start.inWorld')}
  </label>
  {#if where === 'world'}
    <Select
      class="ml-6"
      value={picked}
      options={worldOptions}
      onChange={(v) => (picked = String(v))}
      ariaLabel={$t('bisect.start.worldLabel')}
      dataTestid="bisect-world"
    />
  {/if}
  <StatusMessage message={worldsError} tone="warning" />
</fieldset>

<div class="flex flex-col gap-1 text-sm text-secondary" data-testid="bisect-facts">
  {#if preview !== null}
    {#if preview.mods > 0}
      <p>
        {$t('bisect.start.facts', { mods: preview.mods, launches: preview.launches })}
      </p>
      <p>{$t('bisect.start.size', { size: formatSize($t, preview.copy_bytes) || '0' })}</p>
    {/if}
    {#if (preview.always_on ?? 0) > 0}
      <p>{$t('bisect.start.alwaysOn', { count: preview.always_on ?? 0 })}</p>
    {/if}
    {#if (preview.skipped ?? 0) > 0}
      <p>{$t('bisect.start.skipped', { count: preview.skipped ?? 0 })}</p>
    {/if}
  {:else if previewError === null}
    <Spinner size="sm" labelPlacement="right" label={$t('bisect.start.measuring')} />
  {/if}
  <p>{$t('bisect.start.safe')}</p>
</div>

<StatusMessage message={error ?? previewError ?? blocked} tone="danger" dataTestid="bisect-error" />

<div class="flex flex-wrap justify-end gap-2">
  <button type="button" class="btn-secondary btn-sm" onclick={onClose}>
    {$t('common.cancel')}
  </button>
  <button
    type="button"
    class="btn-primary btn-sm"
    aria-disabled={!canStart}
    onclick={start}
    data-testid="bisect-start">{$t('bisect.start.start')}</button
  >
</div>
