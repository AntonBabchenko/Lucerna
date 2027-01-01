<script lang="ts">
  // The game was not started, because the limit on its file access could not be
  // kept. No "launch anyway": the user turned the limit on, and lifts it in the
  // settings this leads to.
  import type { IsolationProblem } from '$lib/ipc/bindings';
  import { isolationProblemText } from '$lib/ipc/format-error';
  import { t } from '$lib/i18n';
  import ConfirmDialog from '$lib/ui/ConfirmDialog.svelte';

  let {
    problem,
    onClose,
    onOpenSettings,
  }: {
    problem: IsolationProblem;
    onClose: () => void;
    onOpenSettings: () => void;
  } = $props();
</script>

<ConfirmDialog
  title={$t('launch.refused.title')}
  confirmLabel={$t('launch.refused.openSettings')}
  cancelLabel={$t('launch.refused.close')}
  confirmTestid="launch-refused-settings"
  onCancel={onClose}
  onConfirm={onOpenSettings}
>
  {#snippet body()}
    <!-- A reason names folders, and a path has no space to break at. -->
    <p class="text-sm text-secondary [overflow-wrap:anywhere]" data-testid="launch-refused-reason">
      {isolationProblemText(problem)}
    </p>
  {/snippet}
</ConfirmDialog>
