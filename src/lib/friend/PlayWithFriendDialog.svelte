<script lang="ts">
  // «Play with a friend»: connect, hand over the same mods, and what to press in
  // the game. One window, because the three are done once and in this order.
  import { Channel } from '@tauri-apps/api/core';
  import { save } from '@tauri-apps/plugin-dialog';
  import { commands } from '$lib/ipc/bindings';
  import type { FriendPreview, InstanceWithStatus, ModpackExportProgress } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import { t } from '$lib/i18n';
  import { pushSuccess, pushWarning } from '$lib/toasts/toasts.svelte';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import DialogTitle from '$lib/ui/DialogTitle.svelte';
  import Modal from '$lib/ui/Modal.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import { friendFilename } from './connect';
  import type { ConnectId, Licence } from './connect';
  import ConnectSection from './ConnectSection.svelte';

  let {
    instance,
    onClose,
    onSaved,
  }: {
    instance: InstanceWithStatus;
    onClose: () => void;
    /** A file was saved: the card counts changes from it now. */
    onSaved: () => void;
  } = $props();

  // Asked for this window only and about the friend only (spec §6).
  let licence = $state<Licence>('unknown');
  let used = $state<ConnectId>('mcwifipnp');

  let preview = $state<FriendPreview | null>(null);
  let previewError = $state<string | null>(null);
  let resourcepacks = $state(false);
  let shaderpacks = $state(false);
  let saving = $state(false);
  let saveError = $state<string | null>(null);
  let phase = $state<ModpackExportProgress | null>(null);

  let asked = 0;
  async function readPreview() {
    const seq = ++asked;
    preview = null;
    previewError = null;
    const r = await commands.friendPreview(instance.id);
    if (seq !== asked) return;
    if (r.status === 'ok') preview = r.data;
    else previewError = formatError(r.error);
  }
  void readPreview();

  async function saveFile() {
    saveError = null;
    const dest = await save({
      defaultPath: friendFilename(instance.name, new Date()),
      filters: [{ name: $t('friend.set.fileType'), extensions: ['mrpack'] }],
    });
    if (!dest) return;
    saving = true;
    phase = null;
    try {
      const progress = new Channel<ModpackExportProgress>();
      progress.onmessage = (p) => {
        phase = p;
      };
      const r = await commands.friendSave(
        instance.id,
        { include_resourcepacks: resourcepacks, include_shaderpacks: shaderpacks },
        dest,
        progress,
      );
      if (r.status === 'error') {
        saveError = formatError(r.error);
        return;
      }
      if (r.data.remembered) pushSuccess($t('friend.set.saved', { path: r.data.path }));
      else
        pushWarning($t('friend.set.saved', { path: r.data.path }), [$t('friend.set.notTracked')]);
      onSaved();
    } finally {
      saving = false;
    }
  }

  const steps = $derived([
    $t(`friend.game.${used}.open`),
    ...(licence === 'no' && used !== 'e4mc' ? [$t(`friend.game.${used}.noLicence`)] : []),
    $t(`friend.game.${used}.address`),
    $t(`friend.game.${used}.join`),
  ]);
</script>

<Modal
  ariaLabelledby="friend-title"
  {onClose}
  panelClass="w-[min(620px,92vw)] max-h-[var(--dialog-max-h)] flex flex-col"
  closeOnBackdrop={!saving}
  closeOnEscape={!saving}
>
  <header class="p-4 border-b border-border-subtle">
    <DialogTitle id="friend-title" size="lg">{$t('friend.title')}</DialogTitle>
  </header>

  <div class="flex-1 overflow-y-auto p-4 flex flex-col gap-4 text-sm text-secondary">
    <section class="flex flex-col gap-4">
      <h4 class="text-base font-semibold text-primary">{$t('friend.connect.heading')}</h4>
      <ConnectSection {instance} bind:licence bind:used onModsChanged={() => void readPreview()} />
    </section>

    <section
      class="flex flex-col gap-3 border-t border-border-subtle pt-4"
      data-testid="friend-set"
    >
      <h4 class="text-base font-semibold text-primary">{$t('friend.set.heading')}</h4>
      {#if previewError}
        <div class="flex items-center gap-3">
          <p class="text-danger">{previewError}</p>
          <button type="button" class="btn-secondary btn-sm" onclick={() => void readPreview()}
            >{$t('friend.retry')}</button
          >
        </div>
      {:else if !preview}
        <Spinner size="sm" labelPlacement="right" label={$t('friend.set.looking')} />
      {:else}
        <p>
          {$t('friend.set.mods', { count: preview.mods })}
          {#if preview.inside.length > 0}
            {$t('friend.set.inside', {
              count: preview.inside.length,
              names: preview.inside.join(', '),
            })}
          {/if}
        </p>
        {#if preview.has_resourcepacks || preview.has_shaderpacks}
          <div class="flex gap-4">
            {#if preview.has_resourcepacks}
              <label class="flex items-center gap-2"
                ><input type="checkbox" bind:checked={resourcepacks} disabled={saving} />
                {$t('modpacks.export.resourcePacks')}</label
              >
            {/if}
            {#if preview.has_shaderpacks}
              <label class="flex items-center gap-2"
                ><input type="checkbox" bind:checked={shaderpacks} disabled={saving} />
                {$t('modpacks.export.shaderPacks')}</label
              >
            {/if}
          </div>
        {/if}
      {/if}
      <p class="text-xs text-muted">{$t('modpacks.export.configsWarning')}</p>
      <div class="flex items-center gap-3">
        <BusyButton
          class="btn-primary btn-sm flex-shrink-0"
          busy={saving}
          disabled={!preview}
          data-testid="friend-save"
          onclick={() => void saveFile()}>{$t('friend.set.save')}</BusyButton
        >
        <span class="text-xs text-muted">
          {saving && phase
            ? $t(`modpacks.export.phase.${phase.phase}`)
            : $t('friend.set.sendYourself')}
        </span>
      </div>
      {#if saveError}
        <p class="text-danger" role="alert">{saveError}</p>
      {/if}
    </section>

    {#if instance.loader !== 'vanilla'}
      <section class="flex flex-col gap-3 border-t border-border-subtle pt-4">
        <h4 class="text-base font-semibold text-primary">{$t('friend.game.heading')}</h4>
        <ol class="list-decimal pl-5 flex flex-col gap-1" data-testid="friend-steps">
          {#each steps as step (step)}
            <li>{step}</li>
          {/each}
        </ol>
      </section>
    {/if}
  </div>

  <footer class="p-4 border-t border-border-subtle flex justify-end">
    <button type="button" class="btn-secondary btn-sm" onclick={onClose} disabled={saving}
      >{$t('common.close')}</button
    >
  </footer>
</Modal>
