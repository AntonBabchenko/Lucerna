<script lang="ts">
  // Minimise, maximise and close, drawn by the launcher (own-frame.ts). Mounted
  // once in +layout.svelte, above dialogs and tours: whatever is open, the
  // window can be closed. In mini mode they sit in the "Lucerna" row and there is
  // no maximise — the row's own expand button is the way back (window/mod.rs
  // locks the strip).
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { t } from '$lib/i18n';
  import { commands } from '$lib/ipc/bindings';
  import { compactState } from '$lib/layout/compact.svelte';
  import { Icon } from '$lib/ui/icons';
  import { tooltip } from '$lib/ui/tooltip';

  let maximized = $state(false);

  function run(what: string, action: Promise<unknown>) {
    action.catch((e: unknown) => console.error(`[window] could not ${what} the window:`, e));
  }

  onMount(() => {
    const win = getCurrentWindow();
    const read = () =>
      run(
        'read the state of',
        win.isMaximized().then((v) => (maximized = v)),
      );
    read();
    let gone = false;
    let unlisten: (() => void) | null = null;
    run(
      'follow the size of',
      win.onResized(read).then((stop) => {
        if (gone) stop();
        else unlisten = stop;
      }),
    );
    // Without this report the backend puts the system title bar back.
    run('report the buttons of', commands.windowButtonsReady());
    return () => {
      gone = true;
      unlisten?.();
    };
  });

  // A press must not take the focus out of the field or dialog that has it.
  const keepFocus = (e: MouseEvent) => e.preventDefault();
</script>

<div class="window-buttons" class:mini={compactState.value} data-testid="window-buttons">
  <button
    type="button"
    aria-label={$t('window.minimize')}
    use:tooltip={$t('window.minimize')}
    onmousedown={keepFocus}
    onclick={() => run('minimise', getCurrentWindow().minimize())}
  >
    <Icon name="minus" size={14} />
  </button>
  {#if !compactState.value}
    <button
      type="button"
      aria-label={maximized ? $t('window.restore') : $t('window.maximize')}
      use:tooltip={maximized ? $t('window.restore') : $t('window.maximize')}
      onmousedown={keepFocus}
      onclick={() => run('maximise or restore', getCurrentWindow().toggleMaximize())}
    >
      <Icon name={maximized ? 'windowRestore' : 'windowMaximize'} size={12} />
    </button>
  {/if}
  <button
    type="button"
    class="close"
    aria-label={$t('window.close')}
    use:tooltip={$t('window.close')}
    onmousedown={keepFocus}
    onclick={() => run('close', getCurrentWindow().close())}
  >
    <Icon name="close" size={16} />
  </button>
</div>
