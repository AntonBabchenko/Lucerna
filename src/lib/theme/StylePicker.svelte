<script lang="ts">
  // Settings → Appearance → Style: the looks Lucerna ships and the themes the
  // user added. Native radios, so arrows, Tab and the announced "2 of 3" are the
  // browser's. State and saving are style.svelte.ts.
  import { onMount, tick } from 'svelte';
  import { locale, t } from '$lib/i18n';
  import { commands, type ThemeEntry, type ThemeRead } from '$lib/ipc/bindings';
  import { describeStoreError, formatError } from '$lib/ipc/format-error';
  import { saveFailure } from '$lib/settings/app-settings.svelte';
  import { themesGuideUrl } from '$lib/settings/disclaimer';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import ConfirmDialog from '$lib/ui/ConfirmDialog.svelte';
  import { Icon } from '$lib/ui/icons';
  import { openExternalHttps } from '$lib/ui/safe-open';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import { tooltip } from '$lib/ui/tooltip';
  import { pickThemeFile } from './pick-theme-file';
  import { describeThemeProblem } from './problem';
  import { resolvedTheme } from './state.svelte';
  import {
    chooseStyle,
    chosenValue,
    deleteTheme,
    loadThemes,
    styleIssue,
    styleState,
  } from './style.svelte';
  import { BUILT_INS, customValue } from './styles';
  import ThemeImportDialog from './ThemeImportDialog.svelte';
  import { type ColorName, type Palette, palette } from './tokens';

  const STRIP: readonly ColorName[] = ['page', 'surface', 'text', 'accent', 'success'];

  type Row = {
    value: string;
    name: string;
    author: string | null;
    colors: Palette | null;
    /** The imported file behind the row; null for a built-in. */
    entry: ThemeEntry | null;
  };
  // "Keep both" leaves two themes with one name: the file tells them apart.
  function nameOf(entry: ThemeEntry, all: readonly ThemeEntry[]): string {
    if (entry.theme === null) return entry.id;
    const { name } = entry.theme;
    return all.some((e) => e !== entry && e.theme?.name === name) ? `${name} (${entry.id})` : name;
  }
  const rows = $derived<Row[]>([
    ...BUILT_INS.map((b) => ({
      value: b.id,
      name: $t(b.labelKey),
      author: null,
      colors: b.palette(resolvedTheme()),
      entry: null,
    })),
    ...(styleState.list.kind === 'ok' ? styleState.list.entries : []).map((entry, _i, all) => ({
      value: customValue(entry.id),
      name: nameOf(entry, all),
      author: entry.theme?.author ?? null,
      colors: entry.theme ? palette(entry.theme, resolvedTheme()) : null,
      entry,
    })),
  ]);

  // Read again on open: a file may have been put in or taken out by hand.
  onMount(() => void loadThemes());

  const issueText = $derived.by(() => {
    const issue = styleIssue();
    switch (issue?.kind) {
      case undefined:
        // Built-ins still work, so a list that failed is worth a line either way.
        return styleState.list.kind === 'failed'
          ? $t('settings.general.appearance.style.listFailed', { error: styleState.list.error })
          : null;
      case 'unknown':
        return $t('settings.general.appearance.style.unknown');
      case 'missing':
        return $t('settings.general.appearance.style.missing', { name: issue.id });
      case 'unreadable':
        return $t('settings.general.appearance.style.unreadable', {
          name: issue.id,
          reason: describeThemeProblem(issue.problem),
        });
      case 'list_failed':
        return $t('settings.general.appearance.style.listFailed', { error: issue.error });
    }
  });

  let group = $state<HTMLFieldSetElement | undefined>();
  async function choose(value: string) {
    await chooseStyle(value);
    // Going back leaves the choice as it was, so nothing re-renders the radio the
    // browser has already moved: put the mark where the choice is.
    await tick();
    for (const r of group?.querySelectorAll<HTMLInputElement>('input[type="radio"]') ?? []) {
      r.checked = r.value === chosenValue();
    }
  }

  // ── Import ──
  let picking = $state(false);
  let importError = $state<string | null>(null);
  let picked = $state.raw<ThemeRead | null>(null);
  async function importTheme() {
    if (picking) return;
    picking = true;
    importError = null;
    try {
      let path: string | null;
      try {
        path = await pickThemeFile();
      } catch (e) {
        importError = $t('settings.general.appearance.style.pickFailed', {
          error: describeStoreError(e),
        });
        return;
      }
      if (path === null) return;
      const r = await commands.themeRead(path);
      if (r.status === 'ok') picked = r.data;
      else importError = formatError(r.error);
    } catch (e) {
      importError = describeStoreError(e);
    } finally {
      picking = false;
      // No dialog took over: cancelled, or not a theme.
      if (picked === null) await refocus();
    }
  }

  // ── Delete ──
  let removing = $state.raw<{ id: string; name: string; inUse: boolean } | null>(null);
  let removeBusy = $state(false);
  let removeError = $state<string | null>(null);
  let actions = $state<HTMLDivElement | undefined>();
  /** A dialog closed and what it would give the focus back to is gone or was disabled. */
  async function refocus() {
    await tick();
    if (document.activeElement === document.body) actions?.querySelector('button')?.focus();
  }
  async function confirmRemove() {
    if (removing === null || removeBusy) return;
    removeBusy = true;
    removeError = await deleteTheme(removing.id);
    removeBusy = false;
    if (removeError !== null) return;
    removing = null;
    await refocus();
  }
</script>

<div class="flex flex-col gap-2">
  <fieldset class="flex flex-col gap-1" bind:this={group}>
    <legend class="mb-1">
      <h3 class="font-medium text-sm text-primary">
        {$t('settings.general.appearance.style.title')}
      </h3>
    </legend>
    {#each rows as row (row.value)}
      <div class="flex items-center gap-2 rounded border border-border-subtle px-3 py-2">
        <label class="flex min-w-0 flex-1 items-center gap-2 {row.colors ? 'cursor-pointer' : ''}">
          <input
            type="radio"
            name="lucerna-style"
            value={row.value}
            checked={chosenValue() === row.value}
            disabled={row.colors === null}
            onchange={() => void choose(row.value)}
            data-testid="style-{row.value}"
          />
          <span class="flex min-w-0 flex-1 flex-col">
            <span class="truncate text-sm text-primary">{row.name}</span>
            {#if row.author}
              <span class="truncate text-xs text-muted">
                {$t('settings.general.appearance.style.author', { author: row.author })}
              </span>
            {/if}
            {#if row.entry?.problem}
              <span class="text-xs text-danger">{describeThemeProblem(row.entry.problem)}</span>
            {/if}
          </span>
          {#if row.colors}
            <span
              class="flex flex-none overflow-hidden rounded border border-border-emphasis"
              aria-hidden="true"
            >
              {#each STRIP as name (name)}
                <span class="h-4 w-4" style="background:rgb({row.colors[name]})"></span>
              {/each}
            </span>
          {/if}
        </label>
        {#if row.entry}
          {@const id = row.entry.id}
          {@const label = $t('settings.general.appearance.style.delete', { name: row.name })}
          <button
            type="button"
            class="btn-icon btn-icon-sm btn-icon-danger flex-none"
            aria-label={label}
            use:tooltip={label}
            onclick={() => {
              removeError = null;
              removing = { id, name: row.name, inUse: styleState.choice === row.value };
            }}
            data-testid="style-delete-{id}"
          >
            <Icon name="trash" size={14} />
          </button>
        {/if}
      </div>
    {/each}
  </fieldset>

  <StatusMessage dataTestid="style-issue" message={issueText} tone="warning" />
  <!-- A refused save snaps the pick back; this line says why, here. -->
  <StatusMessage dataTestid="save-failure-style" message={saveFailure('style')} tone="danger" />

  <div class="flex flex-wrap items-center gap-3" bind:this={actions}>
    <BusyButton
      class="btn-secondary btn-sm"
      busy={picking}
      onclick={() => void importTheme()}
      data-testid="style-import"
    >
      {$t('settings.general.appearance.style.import')}
    </BusyButton>
    <button
      type="button"
      class="btn-link inline-flex items-center gap-1 text-sm"
      onclick={() => void openExternalHttps(themesGuideUrl($locale))}
      data-testid="style-guide"
    >
      {$t('settings.general.appearance.style.guide')}
      <Icon name="externalLink" size={12} />
    </button>
  </div>
  <StatusMessage dataTestid="style-import-error" message={importError} tone="danger" />
</div>

{#if picked}
  <ThemeImportDialog
    read={picked}
    onClose={() => {
      picked = null;
      void refocus();
    }}
  />
{/if}

{#if removing}
  <ConfirmDialog
    title={$t('settings.general.appearance.style.deleteTitle', { name: removing.name })}
    bodyText={removing.inUse
      ? [
          $t('settings.general.appearance.style.deleteBody'),
          $t('settings.general.appearance.style.deleteBodyInUse'),
        ]
      : $t('settings.general.appearance.style.deleteBody')}
    confirmLabel={$t('settings.general.appearance.style.deleteConfirm')}
    confirmTestid="style-delete-confirm"
    variant="danger"
    busy={removeBusy}
    error={removeError}
    onCancel={() => (removing = null)}
    onConfirm={() => void confirmRemove()}
  />
{/if}
