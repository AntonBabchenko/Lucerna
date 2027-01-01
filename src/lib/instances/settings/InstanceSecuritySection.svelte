<script module lang="ts">
  /** Whether this system has the limit, once any instance told: the section then
   *  keeps its place while the next instance is read. */
  let supportedHere = false;
</script>

<script lang="ts">
  // The Security section of the Settings tab (spec 2027-01-01 §5): limit what
  // the game and its mods may open. Only Windows has it. Elsewhere the section
  // shows only for an instance that came from Windows with the limit on, which
  // would not start here, and offers only to turn it off.
  import { onDestroy } from 'svelte';
  import { get } from 'svelte/store';
  import { open as openFolder } from '@tauri-apps/plugin-dialog';
  import { commands } from '$lib/ipc/bindings';
  import type {
    AllowedFolder,
    FileAccessInfo,
    FileAccessSaved,
    InstanceWithStatus,
    Error as IpcError,
  } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import { t } from '$lib/i18n';
  import ConfirmDialog from '$lib/ui/ConfirmDialog.svelte';
  import { Icon } from '$lib/ui/icons';
  import LoadingPanel from '$lib/ui/LoadingPanel.svelte';
  import Select from '$lib/ui/Select.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import { tooltip } from '$lib/ui/tooltip';
  import { pushWarning } from '$lib/toasts/toasts.svelte';
  import { reportLateFailure } from './late-failure';

  let {
    instance,
    running,
    busy,
  }: {
    instance: InstanceWithStatus;
    /** THIS instance's game is up: what it may open cannot change under it. */
    running: boolean;
    /** A task holds this instance. */
    busy: boolean;
  } = $props();

  type Loaded =
    | { kind: 'loading' }
    | { kind: 'ok'; data: FileAccessInfo }
    | { kind: 'failed'; error: string };
  let loaded = $state<Loaded>({ kind: 'loading' });
  /** What is being written. Every control waits for it. */
  let changing = $state<'limit' | 'folders' | null>(null);
  let changeError = $state<string | null>(null);
  let leftovers = $state<string[]>([]);
  let askOff = $state(false);
  let checkbox = $state<HTMLInputElement | null>(null);

  const info = $derived(loaded.kind === 'ok' ? loaded.data : null);
  const folders = $derived(info?.folders ?? null);
  const on = $derived(folders !== null);
  const locked = $derived(running || busy);
  const off = $derived(locked || changing !== null);
  const shown = $derived(info ? info.supported || on : loaded.kind === 'failed' || supportedHere);

  let gone = false;
  onDestroy(() => (gone = true));
  // A later read wins, and another instance's answer is never shown.
  let seq = 0;
  let shownFor: string | null = null;
  const isStale = (id: string) => gone || shownFor !== id;

  async function load(id: string) {
    const mine = ++seq;
    if (shownFor !== id) {
      shownFor = id;
      loaded = { kind: 'loading' };
      changing = null;
      changeError = null;
      leftovers = [];
      askOff = false;
    }
    let next: Loaded;
    try {
      const r = await commands.fileAccessInfo(id);
      next =
        r.status === 'ok'
          ? { kind: 'ok', data: r.data }
          : { kind: 'failed', error: formatError(r.error) };
    } catch (e) {
      next = { kind: 'failed', error: e instanceof Error ? e.message : String(e) };
    }
    if (mine !== seq) return;
    if (next.kind === 'ok') supportedHere = next.data.supported;
    loaded = next;
  }
  // Again when the game stops: the Embeddium line follows the mods folder.
  $effect(() => {
    void running;
    void load(instance.id);
  });

  async function change(
    what: 'limit' | 'folders',
    write: (
      id: string,
    ) => Promise<{ status: 'ok'; data: FileAccessSaved } | { status: 'error'; error: IpcError }>,
  ) {
    const { id, name } = instance;
    changing = what;
    changeError = null;
    let failure: string | null = null;
    let saved: FileAccessSaved | null = null;
    try {
      const r = await write(id);
      if (r.status === 'ok') saved = r.data;
      else failure = formatError(r.error);
    } catch (e) {
      failure = e instanceof Error ? e.message : String(e);
    }
    if (isStale(id)) {
      if (failure !== null) reportLateFailure(name, get(t)('instance.security.limit'), failure);
      else if (saved && saved.leftovers.length > 0)
        pushWarning(`${name}: ${get(t)('instance.security.leftovers')}`, saved.leftovers);
      return;
    }
    changing = null;
    if (saved) {
      seq++; // an older read must not bring the old state back
      loaded = { kind: 'ok', data: saved.info };
      leftovers = saved.leftovers;
      return;
    }
    changeError = get(t)('instance.security.changeFailed', { error: failure ?? '' });
    syncCheckbox();
    // The write may have failed half way: show what is true now.
    await load(id);
  }

  // `checked` follows the backend, and Svelte writes the DOM only on a change:
  // a click that changed nothing is undone by hand.
  function syncCheckbox() {
    if (checkbox) checkbox.checked = on;
  }

  function onToggle() {
    if (on) {
      askOff = true;
      syncCheckbox();
    } else {
      void change('limit', (id) => commands.setFileAccess(id, true));
    }
  }

  const save = (list: AllowedFolder[]) =>
    change('folders', (id) => commands.setFileAccessFolders(id, list));

  async function addFolder() {
    const { id } = instance;
    let picked: string | string[] | null;
    try {
      picked = await openFolder({ directory: true });
    } catch (e) {
      changeError = get(t)('instance.security.changeFailed', {
        error: e instanceof Error ? e.message : String(e),
      });
      return;
    }
    // Another instance, or the limit went off, while the dialog was open.
    if (typeof picked !== 'string' || isStale(id) || folders === null) return;
    await save([...folders, { path: picked, write: false }]);
  }
</script>

{#if shown}
  <section class="mb-4 flex flex-col" data-testid="settings-security">
    <h3 class="mb-2 text-sm font-medium text-primary">{$t('instance.security.title')}</h3>

    {#if loaded.kind === 'loading'}
      <LoadingPanel label={$t('common.loading')} size="sm" />
    {:else if loaded.kind === 'failed'}
      <StatusMessage
        dataTestid="security-load-failed"
        message={$t('instance.security.loadFailed', { error: loaded.error })}
        tone="danger"
      />
      <div class="mt-1">
        <button
          type="button"
          class="btn-secondary btn-sm"
          onclick={() => void load(instance.id)}
          data-testid="security-retry"
        >
          {$t('instance.security.retry')}
        </button>
      </div>
    {:else if info}
      <div class="flex items-center gap-2">
        <label class="flex cursor-pointer items-start gap-2">
          <input
            bind:this={checkbox}
            type="checkbox"
            class="mt-0.5"
            checked={on}
            disabled={off}
            aria-describedby={locked ? 'security-about security-locked' : 'security-about'}
            onchange={onToggle}
            data-testid="security-limit"
          />
          <span class="text-sm text-primary">{$t('instance.security.limit')}</span>
        </label>
        <span class="rounded bg-subtle px-1.5 py-0.5 text-xs text-secondary">
          {$t('instance.security.beta')}
        </span>
        {#if changing === 'limit'}
          <Spinner size="sm" class="text-muted" />
        {/if}
      </div>
      <p id="security-about" class="mt-1 pl-6 text-xs text-secondary">
        {info.supported ? $t('instance.security.about') : $t('instance.security.otherSystem')}
      </p>

      {#if folders !== null && info.supported}
        <p class="mt-1 pl-6 text-xs text-secondary">{$t('instance.security.modsClosed')}</p>
        {#if info.embeddium_misses_nvidia}
          <StatusMessage
            class="mt-1 pl-6"
            dataTestid="security-embeddium"
            message={$t('instance.security.embeddium')}
            tone="warning"
          />
        {/if}

        <div class="mt-3 flex flex-col gap-1 pl-6" data-testid="security-folders">
          <div class="flex items-center gap-2">
            <h4 class="text-sm font-medium text-primary">{$t('instance.security.folders')}</h4>
            {#if changing === 'folders'}
              <Spinner size="sm" class="text-muted" />
            {/if}
          </div>
          <p class="text-xs text-secondary">{$t('instance.security.foldersHint')}</p>
          {#if folders.length > 0}
            <ul class="mt-1 flex flex-col gap-1">
              {#each folders as folder (folder.path)}
                <li class="flex items-center gap-2" data-testid="security-folder">
                  <span
                    class="min-w-0 flex-1 truncate font-mono text-xs text-primary"
                    use:tooltip={{ text: folder.path, whenOverflowing: true }}
                  >
                    {folder.path}
                  </span>
                  <Select
                    class="w-52 shrink-0"
                    value={folder.write ? 'change' : 'read'}
                    options={[
                      { value: 'read', label: $t('instance.security.read') },
                      { value: 'change', label: $t('instance.security.change') },
                    ]}
                    disabled={off}
                    ariaLabel={$t('instance.security.accessOf', { path: folder.path })}
                    onChange={(v) => {
                      const write = v === 'change';
                      if (write !== folder.write)
                        void save(
                          folders.map((f) => (f.path === folder.path ? { ...f, write } : f)),
                        );
                    }}
                  />
                  <button
                    type="button"
                    class="btn-icon btn-icon-sm shrink-0"
                    disabled={off}
                    aria-label={$t('instance.security.removeFolder', { path: folder.path })}
                    onclick={() => void save(folders.filter((f) => f.path !== folder.path))}
                    data-testid="security-folder-remove"
                  >
                    <Icon name="close" size={14} />
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
          <div class="mt-1">
            <button
              type="button"
              class="btn-secondary btn-sm inline-flex items-center gap-1.5"
              disabled={off}
              onclick={() => void addFolder()}
              data-testid="security-folder-add"
            >
              <Icon name="folderOpen" size={14} />
              {$t('instance.security.addFolder')}
            </button>
          </div>
        </div>
      {/if}

      {#if locked}
        <p id="security-locked" class="mt-1 text-xs text-muted" data-testid="security-locked">
          {running ? $t('instance.security.lockedRunning') : $t('instance.security.lockedBusy')}
        </p>
      {/if}
    {/if}
    <StatusMessage
      class="mt-2 [overflow-wrap:anywhere]"
      dataTestid="security-change-failed"
      message={changeError}
      tone="danger"
    />
    <StatusMessage
      class="mt-2 [overflow-wrap:anywhere]"
      dataTestid="security-leftovers"
      message={leftovers.length > 0 ? $t('instance.security.leftovers') : null}
      details={leftovers}
      tone="warning"
    />
  </section>
{/if}

{#if askOff}
  <ConfirmDialog
    title={$t('instance.security.offTitle')}
    bodyText={$t('instance.security.offBody')}
    confirmLabel={$t('instance.security.offConfirm')}
    confirmTestid="security-off-confirm"
    onCancel={() => (askOff = false)}
    onConfirm={() => {
      askOff = false;
      void change('limit', (id) => commands.setFileAccess(id, false));
    }}
  />
{/if}
