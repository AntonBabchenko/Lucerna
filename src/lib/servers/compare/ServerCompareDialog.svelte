<script lang="ts">
  // «Compare with a profile…» on the server's Connection card: the same list as
  // after a refused join, before anyone joins.
  import { t } from '$lib/i18n';
  import type { InstanceWithStatus, ServerWithStatus } from '$lib/ipc/bindings';
  import { displayCore } from '$lib/servers/core-display';
  import CloseButton from '$lib/ui/CloseButton.svelte';
  import Modal from '$lib/ui/Modal.svelte';
  import Select from '$lib/ui/Select.svelte';
  import ServerCompare from './ServerCompare.svelte';
  import { fittingProfiles } from './selection';

  let {
    server,
    instances,
    onClose,
  }: {
    server: ServerWithStatus;
    instances: InstanceWithStatus[];
    onClose: () => void;
  } = $props();

  const profiles = $derived(fittingProfiles(server, instances));
  let chosen = $state<string | null>(null);
  const profile = $derived(profiles.find((p) => p.id === chosen) ?? profiles[0] ?? null);
  let busy = $state(false);
</script>

<Modal
  ariaLabelledby="server-compare-title"
  {onClose}
  panelClass="w-full max-w-[680px] max-h-[85vh] overflow-y-auto p-5"
  closeOnBackdrop={!busy}
  closeOnEscape={!busy}
  dataTestid="server-compare-dialog"
>
  <div class="flex items-start gap-2">
    <h3 id="server-compare-title" class="min-w-0 flex-1 text-base font-semibold text-primary">
      {$t('servers.compare.dialogTitle', { server: server.name })}
    </h3>
    <CloseButton onClick={() => !busy && onClose()} />
  </div>

  {#if profile === null}
    <p class="mt-3 text-sm text-primary" data-testid="compare-no-profile">
      {$t('servers.compare.noProfile', {
        mc: server.mc_version,
        loader: displayCore(server.loader),
        button: $t('servers.toInstance.button'),
      })}
    </p>
  {:else}
    <div class="my-3 flex items-center gap-2 text-sm">
      <span class="text-muted">{$t('servers.compare.profile')}</span>
      <Select
        value={profile.id}
        options={profiles.map((p) => ({ value: p.id, label: p.name }))}
        ariaLabel={$t('servers.compare.profile')}
        disabled={busy}
        dataTestid="compare-profile"
        onChange={(v) => (chosen = String(v))}
      />
    </div>
    <ServerCompare
      instanceId={profile.id}
      instanceName={profile.name}
      serverId={server.id}
      onCancel={onClose}
      onBusy={(b) => (busy = b)}
    />
  {/if}
</Modal>
