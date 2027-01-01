<!-- «Переименовать…» of a mod group. The caller runs the edit; a refused name keeps the dialog. -->
<script lang="ts">
  import { t } from '$lib/i18n';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import DialogTitle from '$lib/ui/DialogTitle.svelte';
  import Modal from '$lib/ui/Modal.svelte';

  let {
    initial,
    onSubmit,
    onClose,
  }: {
    initial: string;
    /** Null = done; else why not. */
    onSubmit: (name: string) => Promise<string | null>;
    onClose: () => void;
  } = $props();

  const titleId = `mod-group-rename-${crypto.randomUUID()}`;
  // svelte-ignore state_referenced_locally
  let name = $state(initial);
  let busy = $state(false);
  let error = $state<string | null>(null);

  async function submit(): Promise<void> {
    if (busy || name.trim() === '') return;
    busy = true;
    error = null;
    try {
      error = await onSubmit(name);
    } finally {
      busy = false;
    }
    if (error === null) onClose();
  }
</script>

<Modal
  ariaLabelledby={titleId}
  onClose={() => {
    if (!busy) onClose();
  }}
  panelClass="w-[440px] max-w-full p-5 flex flex-col gap-3"
>
  <DialogTitle id={titleId}>{$t('mods.groups.renameTitle')}</DialogTitle>
  <form
    class="flex flex-col gap-3"
    onsubmit={(e) => {
      e.preventDefault();
      void submit();
    }}
  >
    <input
      type="text"
      class="w-full rounded border border-border-emphasis px-2 py-1 text-sm"
      aria-label={$t('mods.groups.nameLabel')}
      autocomplete="off"
      disabled={busy}
      bind:value={name}
      data-autofocus
    />
    {#if error}
      <p class="text-sm text-danger" role="alert">{error}</p>
    {/if}
    <div class="mt-2 flex justify-end gap-2">
      <button type="button" class="btn-secondary btn-sm" disabled={busy} onclick={onClose}>
        {$t('common.cancel')}
      </button>
      <BusyButton type="submit" class="btn-primary btn-sm" {busy} disabled={name.trim() === ''}>
        {$t('mods.groups.renameConfirm')}
      </BusyButton>
    </div>
  </form>
</Modal>
