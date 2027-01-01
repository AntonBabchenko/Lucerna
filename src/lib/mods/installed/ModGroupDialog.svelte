<!--
  «Группа…» for one mod or a selection (spec 2027-01-01-mod-groups §3.4): none, one of the user's
  groups, or a new one. The caller runs the edit and says why it failed; the dialog stays open then.
-->
<script lang="ts">
  import { t } from '$lib/i18n';
  import type { GroupTarget, ModGroupView } from '$lib/ipc/bindings';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import DialogTitle from '$lib/ui/DialogTitle.svelte';
  import Modal from '$lib/ui/Modal.svelte';

  let {
    title,
    groups,
    current,
    onSubmit,
    onClose,
  }: {
    title: string;
    groups: readonly ModGroupView[];
    /** The group the mods are in now: its id, null = none, undefined = not the same for all. */
    current: string | null | undefined;
    /** Null = done; else why not. */
    onSubmit: (target: GroupTarget) => Promise<string | null>;
    onClose: () => void;
  } = $props();

  const uid = crypto.randomUUID();
  const titleId = `mod-group-title-${uid}`;
  const NONE = 'none';
  const NEW = 'new';
  const optionOf = (id: string) => `group:${id}`;

  // With no group yet a new one is the only thing to do here.
  // svelte-ignore state_referenced_locally
  let choice = $state<string | null>(
    groups.length === 0
      ? NEW
      : current === undefined
        ? null
        : current === null
          ? NONE
          : optionOf(current),
  );
  let name = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);

  const options = $derived([
    { value: NONE, label: $t('mods.groups.none') },
    ...groups.map((g) => ({ value: optionOf(g.id), label: g.name })),
    { value: NEW, label: $t('mods.groups.new') },
  ]);
  const canSubmit = $derived(choice !== null && (choice !== NEW || name.trim() !== ''));

  async function submit(): Promise<void> {
    if (!canSubmit || busy) return;
    // The id as it was picked: a group that left the list meanwhile is the backend's to refuse,
    // never «no group», which would take the mods out of every group.
    const target: GroupTarget =
      choice === NEW
        ? { kind: 'new', name }
        : choice === NONE
          ? { kind: 'none' }
          : { kind: 'existing', id: (choice as string).slice(optionOf('').length) };
    busy = true;
    error = null;
    try {
      error = await onSubmit(target);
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
  <DialogTitle id={titleId} class="break-words">{title}</DialogTitle>
  <form
    class="flex min-h-0 flex-col gap-3"
    onsubmit={(e) => {
      e.preventDefault();
      void submit();
    }}
  >
    <div
      class="flex max-h-[50vh] flex-col gap-0.5 overflow-y-auto"
      role="radiogroup"
      aria-labelledby={titleId}
    >
      {#each options as o (o.value)}
        <label
          class="flex cursor-pointer items-center gap-2 rounded px-2 py-1.5 text-sm text-primary hover:bg-subtle"
        >
          <input
            type="radio"
            name={`mod-group-${uid}`}
            class="flex-shrink-0"
            value={o.value}
            bind:group={choice}
            disabled={busy}
            data-autofocus={o.value === choice && choice !== NEW ? '' : undefined}
          />
          <span class="min-w-0 break-words">{o.label}</span>
        </label>
      {/each}
    </div>
    <input
      type="text"
      class="ml-8 rounded border border-border-emphasis px-2 py-1 text-sm"
      placeholder={$t('mods.groups.nameLabel')}
      aria-label={$t('mods.groups.nameLabel')}
      autocomplete="off"
      disabled={busy}
      bind:value={name}
      oninput={() => (choice = NEW)}
      data-autofocus={groups.length === 0 ? '' : undefined}
    />
    {#if error}
      <p class="text-sm text-danger" role="alert">{error}</p>
    {/if}
    <div class="mt-2 flex justify-end gap-2">
      <button type="button" class="btn-secondary btn-sm" disabled={busy} onclick={onClose}>
        {$t('common.cancel')}
      </button>
      <BusyButton type="submit" class="btn-primary btn-sm" {busy} disabled={!canSubmit}>
        {$t('mods.groups.done')}
      </BusyButton>
    </div>
  </form>
</Modal>
