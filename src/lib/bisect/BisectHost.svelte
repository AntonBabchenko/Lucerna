<script lang="ts">
  // App-level host for the mod search (DESIGN §8): opened from the Overview, the logs and the mod
  // list, and it must survive a switch of tabs, so the request is a module store and this
  // self-gating host renders it. Mounted before ModOpsHost: «Turn off» on a result asks through it.
  import { events } from '$lib/ipc/bindings';
  import { listenUntilDestroyed } from '$lib/ipc/listen';
  import BisectDialog from './BisectDialog.svelte';
  import { bisectDialog, closeBisect, refreshBisect } from './bisect.svelte';

  let {
    activeInstanceId = null,
    instanceNameOf = () => null,
    onOpenLogs,
  }: {
    activeInstanceId?: string | null;
    instanceNameOf?: (id: string) => string | null;
    onOpenLogs: () => void;
  } = $props();

  // The Overview's line: a search that was left is found again after a restart.
  $effect(() => {
    if (activeInstanceId !== null) void refreshBisect(activeInstanceId);
  });

  listenUntilDestroyed([
    events.bisectChanged.listen(({ payload }) => void refreshBisect(payload.instance_id)),
    events.processSpawned.listen(({ payload }) => {
      if (payload.trial) void refreshBisect(payload.instance_id);
    }),
  ]);
</script>

{#if bisectDialog.instanceId !== null}
  {#key bisectDialog.instanceId}
    <BisectDialog
      instanceId={bisectDialog.instanceId}
      instanceName={instanceNameOf(bisectDialog.instanceId)}
      showsMods={bisectDialog.instanceId === activeInstanceId}
      onClose={closeBisect}
      onOpenLogs={() => {
        closeBisect();
        onOpenLogs();
      }}
    />
  {/key}
{/if}
