<script lang="ts">
  // «How to connect»: which mod opens the world to the friend, and what each of
  // them costs. Nothing is installed without a click, and what a mod asks of the
  // user stands next to its button.
  import { commands } from '$lib/ipc/bindings';
  import type { InstalledMod, InstanceWithStatus } from '$lib/ipc/bindings';
  import { displayLoader } from '$lib/instances/loader-display';
  import { formatError } from '$lib/ipc/format-error';
  import { t } from '$lib/i18n';
  import { installModWithDeps } from '$lib/tasks/adapters/mod-install';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import StatusBadge from '$lib/ui/cards/StatusBadge.svelte';
  import { Icon } from '$lib/ui/icons';
  import SegmentedControl from '$lib/ui/SegmentedControl.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import { CONNECT_MODS, offer, stateOf } from './connect';
  import type { BuildAnswer, ConnectId, Licence } from './connect';

  let {
    instance,
    licence = $bindable(),
    used = $bindable(),
    onModsChanged,
  }: {
    instance: InstanceWithStatus;
    licence: Licence;
    /** The mod the steps for the game describe: the one in use, else the first offered. */
    used: ConnectId;
    onModsChanged: () => void;
  } = $props();

  const NAMES: Record<ConnectId, string> = {
    mcwifipnp: 'LAN World Plug-n-Play',
    e4mc: 'e4mc',
    e4all: 'e4all',
  };

  let installed = $state<InstalledMod[] | null>(null);
  let listError = $state<string | null>(null);
  let answers = $state<Partial<Record<ConnectId, BuildAnswer>>>({});
  let busy = $state<ConnectId | null>(null);
  let failed = $state<{ id: ConnectId; message: string } | null>(null);
  let othersOpen = $state(false);

  const hasLoader = $derived(instance.loader !== 'vanilla');
  const offered = $derived(offer(licence));

  async function readInstalled() {
    const r = await commands.modsListInstalled(instance.id);
    if (r.status === 'ok') {
      installed = r.data;
      listError = null;
    } else {
      // Without the list an installed mod would be offered again.
      installed = null;
      listError = formatError(r.error);
    }
  }

  async function ask(id: ConnectId) {
    answers[id] = { kind: 'loading' };
    const r = await commands.friendConnectBuild(instance.id, CONNECT_MODS[id].projectId);
    answers[id] =
      r.status === 'ok'
        ? { kind: 'answered', build: r.data }
        : { kind: 'failed', message: formatError(r.error) };
  }

  // The window is made anew for every instance, so this runs once.
  // svelte-ignore state_referenced_locally
  if (hasLoader) {
    void readInstalled();
    void ask(offered.first);
  }

  $effect(() => {
    if (!othersOpen) return;
    for (const id of offered.others) if (!answers[id]) void ask(id);
  });

  const inUse = (id: ConnectId) =>
    installed !== null && stateOf(id, installed, { kind: 'loading' }).kind === 'installed';
  $effect(() => {
    used = [offered.first, ...offered.others].find(inUse) ?? offered.first;
  });

  async function change(id: ConnectId, run: () => Promise<{ status: string; error?: unknown }>) {
    busy = id;
    failed = null;
    try {
      const r = await run();
      if (r.status === 'error') failed = { id, message: formatError(r.error as never) };
      await readInstalled();
      onModsChanged();
    } finally {
      busy = null;
    }
  }
  const install = (id: ConnectId, versionId: string) =>
    change(id, () =>
      installModWithDeps(
        instance.id,
        NAMES[id],
        { source: 'modrinth', project_id: CONNECT_MODS[id].projectId, version_id: versionId },
        [],
      ),
    );
  const turnOn = (id: ConnectId, sha1: string) =>
    change(id, () => commands.modsEnable(instance.id, sha1));
</script>

{#snippet modCard(id: ConnectId, main: boolean)}
  {@const state = installed ? stateOf(id, installed, answers[id] ?? { kind: 'loading' }) : null}
  <div
    data-ui="card"
    class="rounded-xl border border-border-subtle bg-surface p-3.5 flex flex-col gap-2"
    data-testid="friend-mod-{id}"
  >
    <div class="flex items-center justify-between gap-3 min-h-8">
      <span class="font-medium text-primary flex items-center gap-2">
        {NAMES[id]}
        {#if state?.kind === 'available' && state.beta}
          <StatusBadge variant="warning">{$t('friend.connect.beta')}</StatusBadge>
        {/if}
      </span>
      {#if state?.kind === 'installed'}
        <StatusBadge variant="success">{$t('friend.connect.installed')}</StatusBadge>
      {:else if state?.kind === 'disabled'}
        <BusyButton
          class="btn-secondary btn-sm"
          busy={busy === id}
          disabled={busy !== null}
          onclick={() => void turnOn(id, state.sha1)}>{$t('friend.connect.turnOn')}</BusyButton
        >
      {:else if state?.kind === 'available'}
        <BusyButton
          class="{main ? 'btn-primary' : 'btn-secondary'} btn-sm"
          busy={busy === id}
          disabled={busy !== null}
          onclick={() => void install(id, state.versionId)}
          >{$t('friend.connect.install')}</BusyButton
        >
      {:else if state?.kind === 'loading' || (!state && !listError)}
        <Spinner size="sm" labelPlacement="right" label={$t('friend.connect.looking')} />
      {:else if state?.kind === 'unknown'}
        <button type="button" class="btn-secondary btn-sm" onclick={() => void ask(id)}
          >{$t('friend.retry')}</button
        >
      {:else if listError}
        <button type="button" class="btn-secondary btn-sm" onclick={() => void readInstalled()}
          >{$t('friend.retry')}</button
        >
      {/if}
    </div>
    {#if failed?.id === id}
      <p class="text-danger" role="alert">{failed.message}</p>
    {/if}
    {#if listError}
      <p class="text-danger">{listError}</p>
    {:else if state?.kind === 'unknown'}
      <p class="text-danger">{$t('friend.connect.unknown', { reason: state.message })}</p>
    {:else if state?.kind === 'no-build'}
      <p class="text-warning-text">
        {$t('friend.connect.noBuild', {
          name: NAMES[id],
          mc: instance.mc_version,
          loader: displayLoader(instance.loader),
        })}
      </p>
    {:else if state?.kind === 'blocked'}
      <p class="text-warning-text">{$t('friend.connect.blocked', { other: NAMES[state.by] })}</p>
    {/if}
    <p>{$t(`friend.connect.${id}.what`)}</p>
    <p class="text-xs text-muted">{$t(`friend.connect.${id}.cost`)}</p>
  </div>
{/snippet}

{#if !hasLoader}
  <p data-testid="friend-needs-loader">{$t('friend.connect.needsLoader')}</p>
{:else}
  <div class="flex items-center gap-3 flex-wrap">
    <span>{$t('friend.connect.licence')}</span>
    <SegmentedControl
      variant="boxed"
      ariaLabel={$t('friend.connect.licence')}
      value={licence === 'unknown' ? null : licence}
      options={[
        { value: 'yes', label: $t('friend.connect.yes') },
        { value: 'no', label: $t('friend.connect.no') },
      ]}
      onChange={(v) => (licence = v === 'no' ? 'no' : 'yes')}
    />
  </div>
  {#if licence === 'no'}
    <p class="text-warning-text" data-testid="friend-no-licence">
      {$t('friend.connect.noLicence')}
    </p>
  {/if}
  {@render modCard(offered.first, true)}
  <div class="flex flex-col gap-3">
    <button
      type="button"
      class="flex items-center gap-1 text-accent w-fit"
      aria-expanded={othersOpen}
      data-testid="friend-other-ways"
      onclick={() => (othersOpen = !othersOpen)}
    >
      <Icon name={othersOpen ? 'chevronDown' : 'caret'} size={12} />
      {$t('friend.connect.others')}
    </button>
    {#if othersOpen}
      {#each offered.others as id (id)}
        {@render modCard(id, false)}
      {/each}
    {/if}
  </div>
  <p class="text-xs text-muted">{$t('friend.connect.russia')}</p>
{/if}
