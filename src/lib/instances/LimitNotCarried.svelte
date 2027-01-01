<script lang="ts">
  // What is made from an instance with limited file access starts without the
  // limit, and the dialog that makes it says so.
  import { commands } from '$lib/ipc/bindings';

  let { instanceId, text }: { instanceId: string; text: string } = $props();

  let limited = $state(false);
  let seq = 0;
  async function load(id: string) {
    const mine = ++seq;
    limited = false;
    try {
      const r = await commands.fileAccessInfo(id);
      if (mine === seq) limited = r.status === 'ok' && r.data.folders !== null;
    } catch {
      // Not known: nothing is claimed either way. The copy never carries the limit.
      if (mine === seq) limited = false;
    }
  }
  $effect(() => void load(instanceId));
</script>

{#if limited}
  <p
    class="mt-2 rounded-md bg-subtle px-3 py-2 text-xs text-secondary"
    data-testid="limit-not-carried"
  >
    {text}
  </p>
{/if}
