<script lang="ts">
  // «New set from a friend»: a file of a set that is already here. Says what it
  // would change, and changes nothing until it is told to.
  import { commands } from '$lib/ipc/bindings';
  import type { FriendDiff, FriendTarget } from '$lib/ipc/bindings';
  import { formatDate } from '$lib/format/date-time';
  import { locale, t } from '$lib/i18n';
  import { formatError } from '$lib/ipc/format-error';
  import { fileProgress } from '$lib/modpacks/modpack-update-flow.svelte';
  import type { UpdateFileProgress } from '$lib/modpacks/modpack-update-flow.svelte';
  import ModpackUpdateProgress from '$lib/modpacks/ModpackUpdateProgress.svelte';
  import { defaultBackupWorlds } from '$lib/modpacks/switch-risks';
  import { applyFriendUpdate } from '$lib/tasks/adapters/pack-update';
  import { pushSuccess, pushWarning } from '$lib/toasts/toasts.svelte';
  import DialogTitle from '$lib/ui/DialogTitle.svelte';
  import Modal from '$lib/ui/Modal.svelte';
  import Select from '$lib/ui/Select.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';

  let {
    path,
    targets,
    unreadable,
    onCancel,
    onSeparate,
    onUpdated,
  }: {
    path: string;
    /** Instances made from this set, the most recently updated first. At least one. */
    targets: FriendTarget[];
    /** Instances whose record could not be read: one of them may be a match. */
    unreadable: string[];
    onCancel: () => void;
    onSeparate: () => void;
    onUpdated: (instanceId: string) => void;
  } = $props();

  // svelte-ignore state_referenced_locally
  let chosen = $state(targets[0]!.instance_id);
  const target = $derived(targets.find((x) => x.instance_id === chosen) ?? targets[0]!);

  let diff = $state<FriendDiff | null>(null);
  let worlds = $state<number | null>(0);
  let error = $state<string | null>(null);
  let takeSettings = $state(false);
  // `null` until the user touches the box: the default follows the risk.
  let backupChoice = $state<boolean | null>(null);
  const backup = $derived(
    worlds !== 0 && (backupChoice ?? (diff ? defaultBackupWorlds(diff) : false)),
  );
  let applying = $state(false);
  let progress = $state<UpdateFileProgress | null>(null);

  let asked = 0;
  async function compare(id: string) {
    const seq = ++asked;
    diff = null;
    error = null;
    takeSettings = false;
    backupChoice = null;
    const [changes, names] = await Promise.all([
      commands.friendComputeUpdate(id, path),
      commands.listWorldNames(id),
    ]);
    if (seq !== asked) return;
    // Unknown is not zero: the copy is still offered, without a number.
    worlds = names.status === 'ok' ? names.data.length : null;
    if (changes.status === 'ok') diff = changes.data;
    else error = formatError(changes.error);
  }
  $effect(() => {
    void compare(chosen);
  });

  async function update() {
    if (!diff) return;
    const { instance_id: id, name } = target;
    applying = true;
    progress = null;
    error = null;
    const out = await applyFriendUpdate(
      name,
      id,
      path,
      diff.sha256,
      { backupWorlds: backup, takeSenderSettings: takeSettings },
      (p) => {
        progress = fileProgress(p) ?? progress;
      },
    );
    applying = false;
    if (out.status === 'cancelled') return;
    if (out.status === 'error') {
      // The list was of a file or an instance that may have changed since.
      diff = null;
      error = out.message;
      return;
    }
    if (out.leftIn) {
      pushWarning($t('friend.update.done', { name }), [
        $t('friend.update.leftIn', { folder: out.leftIn }),
      ]);
    } else pushSuccess($t('friend.update.done', { name }));
    onUpdated(id);
  }

  const groups = $derived(
    diff
      ? [
          { label: $t('friend.update.added'), names: diff.added },
          { label: $t('friend.update.updated'), names: diff.updated },
          { label: $t('friend.update.removed'), names: diff.removed },
        ].filter((g) => g.names.length > 0)
      : [],
  );
</script>

<Modal
  ariaLabelledby="friend-set-title"
  onClose={onCancel}
  panelClass="w-[min(560px,92vw)] max-h-[85vh] flex flex-col"
  closeOnBackdrop={!applying}
  closeOnEscape={!applying}
>
  <header class="p-4 border-b border-border-subtle">
    <DialogTitle id="friend-set-title" size="lg">{$t('friend.update.title')}</DialogTitle>
  </header>

  <div class="flex-1 overflow-y-auto p-4 flex flex-col gap-4 text-sm text-secondary">
    {#if targets.length > 1}
      <div class="flex flex-col gap-1">
        <span>{$t('friend.update.which')}</span>
        <Select
          value={chosen}
          options={targets.map((x) => ({ value: x.instance_id, label: x.name }))}
          onChange={(v) => (chosen = String(v))}
          disabled={applying}
          ariaLabel={$t('friend.update.which')}
          dataTestid="friend-set-target"
        />
      </div>
    {:else}
      <p>{$t('friend.update.intro', { name: target.name })}</p>
    {/if}
    {#if unreadable.length > 0}
      <p class="text-warning-text">
        {$t('friend.update.unreadable', { names: unreadable.join(', ') })}
      </p>
    {/if}

    {#if error}
      <div class="flex items-start gap-3">
        <p class="text-danger flex-1" role="alert">{error}</p>
        <button type="button" class="btn-secondary btn-sm" onclick={() => void compare(chosen)}
          >{$t('friend.retry')}</button
        >
      </div>
    {:else if applying}
      <ModpackUpdateProgress {progress} />
    {:else if !diff}
      <Spinner size="sm" labelPlacement="right" label={$t('friend.update.comparing')} />
    {:else if diff.same}
      <p>{$t('friend.update.same')}</p>
    {:else}
      {#if diff.older}
        <p class="text-warning-text" data-testid="friend-set-older">
          {$t('friend.update.older', {
            date: formatDate($locale, diff.created_unix_ms ?? 0, {
              day: 'numeric',
              month: 'long',
              year: 'numeric',
            }),
          })}
        </p>
      {/if}
      <div
        data-ui="card"
        class="rounded-xl border border-border-subtle bg-surface p-3.5 flex flex-col gap-1"
      >
        {#each groups as g (g.label)}
          <p>{g.label} <b class="font-semibold text-primary">{g.names.join(', ')}</b></p>
        {:else}
          <p>{$t('friend.update.modsSame')}</p>
        {/each}
        {#if diff.settings_taken > 0}
          <p>{$t('friend.update.settingsTaken', { count: diff.settings_taken })}</p>
        {/if}
      </div>
      {#if diff.version_bump}
        {@const bump = diff.version_bump}
        <p class="text-warning-text">
          {bump.old_game_version === bump.new_game_version
            ? $t('friend.update.loaderBump')
            : $t('modpacks.update.versionBump', {
                oldVersion: bump.old_game_version,
                newVersion: bump.new_game_version,
              })}
        </p>
      {/if}
      {#if diff.inside.length > 0}
        <p class="text-warning-text" data-testid="friend-set-inside">
          {$t('friend.update.inside', { names: diff.inside.join(', ') })}
        </p>
      {/if}
      {#if diff.replaces_own.length > 0}
        <p class="text-warning-text" data-testid="friend-set-replaces">
          {$t('friend.update.replacesOwn', { names: diff.replaces_own.join(', ') })}
        </p>
      {/if}
      <p data-testid="friend-set-stays">
        {$t(diff.replaces_own.length > 0 ? 'friend.update.restStays' : 'friend.update.stays')}
      </p>
      {#if diff.settings_conflicts > 0}
        <div class="flex flex-col gap-1">
          <label class="flex items-start gap-2 text-primary">
            <input
              type="checkbox"
              class="mt-0.5"
              bind:checked={takeSettings}
              aria-describedby="friend-take-hint"
              data-testid="friend-set-take"
            />
            {$t('friend.update.take', { count: diff.settings_conflicts })}
          </label>
          <p id="friend-take-hint" class="text-xs text-muted pl-6">
            {$t('friend.update.takeHint')}
          </p>
        </div>
      {/if}
      {#if worlds !== 0}
        <label class="flex items-start gap-2 text-primary">
          <input
            type="checkbox"
            class="mt-0.5"
            checked={backup}
            onchange={(e) => (backupChoice = e.currentTarget.checked)}
            data-testid="friend-set-backup"
          />
          {worlds === null
            ? $t('modpacks.update.backupWorldsNoCount')
            : $t('modpacks.update.backupWorlds', { count: worlds })}
        </label>
      {/if}
    {/if}
  </div>

  <footer class="p-4 border-t border-border-subtle flex flex-wrap justify-end gap-2">
    <button type="button" class="btn-secondary btn-sm" onclick={onCancel} disabled={applying}
      >{$t(diff?.same ? 'common.close' : 'common.cancel')}</button
    >
    {#if !diff?.same}
      <button
        type="button"
        class="btn-secondary btn-sm"
        onclick={onSeparate}
        disabled={applying}
        data-testid="friend-set-separate">{$t('friend.update.separate')}</button
      >
    {/if}
    {#if diff && !diff.same && !applying}
      <button
        type="button"
        class="{diff.older ? 'btn-warning' : 'btn-primary'} btn-sm"
        onclick={() => void update()}
        data-testid="friend-set-apply"
        >{$t(diff.older ? 'friend.update.applyOlder' : 'friend.update.apply')}</button
      >
    {/if}
  </footer>
</Modal>
