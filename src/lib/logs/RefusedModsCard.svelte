<script lang="ts">
  // The mods a server that is not the user's own named when it refused the
  // player, each with its own button (spec 2027-01-01 server-mod-mismatch §7).
  // `refused-view` decides what a row says and offers; this asks the
  // catalogues and runs the buttons.
  import { untrack } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { t } from '$lib/i18n';
  import {
    commands,
    type LoaderKind,
    type ModVersion,
    type RefusedMod,
    type RepairChoice,
    type ResolveTier,
    type WantedMod,
  } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import { createCandidateInstall } from '$lib/logs/candidate-install.svelte';
  import {
    deferOrRunRepair,
    forgetCompleted,
    isCompleted,
    isDeferred,
  } from '$lib/logs/deferred-repairs.svelte';
  import {
    actionsOf,
    describe,
    type RefusedAction,
    rowKey,
    wantedOf,
  } from '$lib/logs/refused-view';
  import DependencyDialog from '$lib/mods/DependencyDialog.svelte';
  import { pushWarning } from '$lib/toasts/toasts.svelte';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import Select from '$lib/ui/Select.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';

  let {
    mods,
    instanceId,
    mcVersion,
    loader,
    gameRunning = false,
    onSearch,
  }: {
    mods: RefusedMod[];
    instanceId: string;
    mcVersion: string;
    loader: LoaderKind;
    /** Any game, not only this profile's: repairs wait for the last one to close. */
    gameRunning?: boolean;
    /** Look for this name in Add-ons. */
    onSearch: (query: string) => void;
  } = $props();

  const tiers = new SvelteMap<string, ResolveTier>();
  const working = new SvelteSet<string>();
  // Versions to pick from, per row, once the user asked for them.
  const versions = new SvelteMap<string, ModVersion[]>();
  const picked = new SvelteMap<string, string>();
  const installs = createCandidateInstall(() => ({ instanceId, mcVersion, loader }));

  async function ask(rows: RefusedMod[]) {
    const asked = rows
      .map((m) => ({ key: rowKey(m), wanted: wantedOf(m) }))
      .filter((a): a is { key: string; wanted: WantedMod } => a.wanted !== null);
    if (asked.length === 0) return;
    for (const a of asked) tiers.delete(a.key);
    const res = await commands.resolveRefusedMods(
      instanceId,
      asked.map((a) => a.wanted),
    );
    asked.forEach((a, i) => {
      // A failed call asked nobody: the row offers to try again.
      tiers.set(a.key, res.status === 'ok' ? res.data[i] : { tier: 'unreachable' });
    });
  }

  $effect(() => {
    void mods;
    untrack(() => {
      // A list read from the log leaves out what is settled, so nothing in it is done.
      for (const m of mods) forgetCompleted(instanceId, sha1Of(m));
      installs.forget();
      void ask(mods);
    });
  });

  const sha1Of = (m: RefusedMod) => (m.fix.kind === 'install' ? null : m.fix.sha1);
  const isQueued = (m: RefusedMod) => sha1Of(m) !== null && isDeferred(instanceId, sha1Of(m));
  const isDone = (m: RefusedMod) =>
    installs.isDone(rowKey(m)) || (sha1Of(m) !== null && isCompleted(instanceId, sha1Of(m)));
  const allDone = $derived(mods.every(isDone));

  async function repair(m: RefusedMod, sha1: string, choice: RepairChoice) {
    const key = rowKey(m);
    working.add(key);
    try {
      await deferOrRunRepair(gameRunning, { instanceId, sha1, label: m.name, choice });
    } finally {
      working.delete(key);
    }
  }

  async function loadVersions(m: RefusedMod, a: Extract<RefusedAction, { kind: 'pick_version' }>) {
    const key = rowKey(m);
    working.add(key);
    try {
      const res = await commands.modsVersions(a.source, a.projectId, mcVersion, loader);
      if (res.status === 'ok') versions.set(key, res.data);
      else pushWarning($t('logs.repair.refusedMods.readFailed', { error: formatError(res.error) }));
    } finally {
      working.delete(key);
    }
  }

  function putPicked(m: RefusedMod, a: Extract<RefusedAction, { kind: 'pick_version' }>) {
    const version_id = picked.get(rowKey(m));
    if (!version_id) return;
    const target = { source: a.source, project_id: a.projectId, version_id };
    void repair(m, a.sha1, { kind: 'swap_version', old_sha1: a.sha1, target });
  }
</script>

{#snippet button(
  m: RefusedMod,
  kind: string,
  label: string,
  klass: string,
  busy: boolean,
  run: () => void,
)}
  <BusyButton
    class={`${klass} btn-xs shrink-0 whitespace-nowrap`}
    {busy}
    disabled={working.has(rowKey(m)) || installs.isBusy(rowKey(m))}
    aria-label={`${label}: ${m.name}`}
    data-testid={`refused-${kind}-${rowKey(m)}`}
    onclick={run}
  >
    {label}
  </BusyButton>
{/snippet}

{#snippet action(m: RefusedMod, a: RefusedAction, only: boolean)}
  {@const key = rowKey(m)}
  {#if a.kind === 'checking'}
    <Spinner size="sm" />
  {:else if a.kind === 'retry'}
    {@render button(
      m,
      'retry',
      $t('logs.repair.refusedMods.retry'),
      'btn-secondary',
      false,
      () => void ask([m]),
    )}
  {:else if a.kind === 'install'}
    {@render button(
      m,
      'install',
      $t('logs.repair.refusedMods.install', { version: a.candidate.version_label }),
      'btn-primary',
      installs.isBusy(key),
      () => void installs.start(key, a.candidate),
    )}
  {:else if a.kind === 'swap'}
    {@render button(
      m,
      'swap',
      $t('logs.repair.refusedMods.swap', { version: a.candidate.version_label }),
      'btn-primary',
      working.has(key),
      () =>
        void repair(m, a.sha1, {
          kind: 'swap_version',
          old_sha1: a.sha1,
          target: a.candidate.target,
        }),
    )}
  {:else if a.kind === 'pick_version' && !versions.has(key)}
    {@render button(
      m,
      'pick',
      $t('logs.repair.refusedMods.pickVersion'),
      'btn-primary',
      working.has(key),
      () => void loadVersions(m, a),
    )}
  {:else if a.kind === 'enable'}
    {@render button(
      m,
      'enable',
      $t('logs.repair.refusedMods.enable'),
      'btn-primary',
      working.has(key),
      () => void repair(m, a.sha1, { kind: 'enable_mod', sha1: a.sha1 }),
    )}
  {:else if a.kind === 'disable'}
    {@render button(
      m,
      'disable',
      $t('logs.repair.refusedMods.disable'),
      'btn-secondary',
      only && working.has(key),
      () => void repair(m, a.sha1, { kind: 'disable_mod', sha1: a.sha1 }),
    )}
  {:else if a.kind === 'search'}
    {@render button(m, 'search', $t('logs.repair.refusedMods.search'), 'btn-secondary', false, () =>
      onSearch(m.title ?? m.name),
    )}
  {/if}
{/snippet}

{#if mods.length === 0}
  <p class="text-sm text-primary" data-testid="refused-none">
    {$t('logs.repair.refusedMods.allDone')}
  </p>
{:else}
  <ul
    class="max-h-[50vh] overflow-y-auto rounded border border-border-subtle bg-surface"
    data-testid="refused-mods"
  >
    {#each mods as m (rowKey(m))}
      {@const key = rowKey(m)}
      {@const tier = tiers.get(key)}
      {@const actions = actionsOf(m, tier)}
      {@const neededBy = 'needed_by' in m.fix ? m.fix.needed_by : []}
      <li
        class="border-t border-border-subtle px-3 py-1 text-sm first:border-t-0"
        data-testid={`refused-row-${key}`}
      >
        <div class="flex min-h-7 flex-wrap items-center gap-2">
          <span class="min-w-0 break-words text-primary">{m.name}</span>
          <span class="text-xs text-muted">
            {describe(m, tier)
              .map((s) => $t(s.key, s.values))
              .join(' · ')}
          </span>
          <span class="ml-auto flex min-h-7 items-center gap-2" aria-live="polite">
            {#if isDone(m)}
              <span class="text-xs font-semibold text-success">
                {$t('logs.repair.refusedMods.done')}
              </span>
            {:else if isQueued(m)}
              <span class="text-xs font-semibold text-accent">
                {$t('logs.repair.refusedMods.queued')}
              </span>
            {:else}
              {#each actions as a (a.kind)}
                {@render action(m, a, actions.length === 1)}
              {/each}
            {/if}
          </span>
        </div>

        {#if !isDone(m) && !isQueued(m)}
          {#each actions as a (a.kind)}
            {#if a.kind === 'choose'}
              <ul class="space-y-1 pb-1 pl-3">
                {#each a.candidates as c (c.target.source + c.target.project_id)}
                  <li class="flex min-h-7 items-center gap-2">
                    <span class="min-w-0 break-words text-primary">{c.display.name}</span>
                    <BusyButton
                      class="btn-secondary btn-xs ml-auto shrink-0 whitespace-nowrap"
                      busy={installs.isBusy(key)}
                      aria-label={`${$t('logs.repair.refusedMods.install', { version: c.version_label })}: ${c.display.name}`}
                      data-testid={`refused-choose-${c.target.project_id}`}
                      onclick={() => void installs.start(key, c)}
                    >
                      {$t('logs.repair.refusedMods.install', { version: c.version_label })}
                    </BusyButton>
                  </li>
                {/each}
              </ul>
            {:else if a.kind === 'pick_version'}
              {@const list = versions.get(key)}
              {#if list?.length === 0}
                <p class="pb-1 text-xs text-muted">{$t('logs.repair.refusedMods.noVersions')}</p>
              {:else if list}
                {@const chosen = list.find((v) => v.version_id === picked.get(key))}
                <div class="flex flex-wrap items-center gap-2 pb-1">
                  <Select
                    value={picked.get(key) ?? null}
                    options={list.map((v) => ({ value: v.version_id, label: v.version_number }))}
                    placeholder={$t('logs.repair.refusedMods.pickVersion')}
                    ariaLabel={$t('logs.repair.refusedMods.versionOf', { name: m.name })}
                    dataTestid={`refused-version-${key}`}
                    onChange={(v) => picked.set(key, String(v))}
                  />
                  {#if chosen}
                    {@render button(
                      m,
                      'put',
                      $t('logs.repair.refusedMods.swap', { version: chosen.version_number }),
                      'btn-primary',
                      working.has(key),
                      () => putPicked(m, a),
                    )}
                  {/if}
                  {#if m.server_version === null}
                    <!-- NeoForge's own screen shows protocol numbers, not versions of the mod. -->
                    <p class="text-xs text-muted">
                      {$t(
                        loader === 'neoforge'
                          ? 'logs.repair.refusedMods.pickHintNeoforge'
                          : 'logs.repair.refusedMods.pickHint',
                      )}
                    </p>
                  {/if}
                </div>
              {/if}
            {/if}
          {/each}
          {#if neededBy.length > 0 && actions.some((a) => a.kind === 'disable')}
            <p class="pb-1 text-xs text-warning-text">
              {$t('logs.repair.refusedMods.neededBy', { names: neededBy.join(', ') })}
            </p>
          {/if}
        {/if}
      </li>
    {/each}
  </ul>
  {#if allDone}
    <p class="mt-2 text-sm font-semibold text-success" role="status" data-testid="refused-rejoin">
      {$t('logs.repair.refusedMods.rejoin')}
    </p>
  {/if}
{/if}

{#if installs.prompt}
  {@const prompt = installs.prompt}
  <!-- Keyed: the next mod's question is another dialog, with its own choices. -->
  {#key prompt}
    <DependencyDialog
      primary={prompt.primary}
      primaryProjectName={prompt.primaryProjectName}
      required={prompt.required}
      optional={prompt.optional}
      incompatible={prompt.incompatible}
      unresolvable={prompt.unresolvable}
      loaderRequirements={prompt.loaderRequirements}
      onCancel={installs.cancel}
      onConfirm={(chosen) => void installs.confirm(chosen)}
    />
  {/key}
{/if}
