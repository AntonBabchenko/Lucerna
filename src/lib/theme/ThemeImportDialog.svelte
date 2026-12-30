<script lang="ts">
  // What a picked theme file holds, before it is added: how it looks in each
  // mode, what in it Lucerna does not know, what is hard to read, and — for a
  // name that is taken — whether it takes that theme's place. It stays open when
  // the user goes back from the preview, so the theme can be added without use.
  import { tick } from 'svelte';
  import { t } from '$lib/i18n';
  import type { TranslationKey } from '$lib/i18n/keys.generated';
  import type { ThemeRead } from '$lib/ipc/bindings';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import DialogTitle from '$lib/ui/DialogTitle.svelte';
  import Modal from '$lib/ui/Modal.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import { type FillName, findings, shownRatio, type TextName, worstPerText } from './contrast';
  import { addTheme, replacesTheOneInUse, styleState } from './style.svelte';
  import ThemeSwatch from './ThemeSwatch.svelte';
  import { MODES, palette } from './tokens';

  let { read, onClose }: { read: ThemeRead; onClose: () => void } = $props();

  const TEXT = {
    text: 'settings.general.appearance.style.text.text',
    textSecondary: 'settings.general.appearance.style.text.textSecondary',
    textMuted: 'settings.general.appearance.style.text.textMuted',
    accentText: 'settings.general.appearance.style.text.accentText',
    successText: 'settings.general.appearance.style.text.successText',
    warningText: 'settings.general.appearance.style.text.warningText',
    dangerText: 'settings.general.appearance.style.text.dangerText',
    onAccent: 'settings.general.appearance.style.text.onAccent',
    onSuccess: 'settings.general.appearance.style.text.onSuccess',
    onDanger: 'settings.general.appearance.style.text.onDanger',
    borderStrong: 'settings.general.appearance.style.text.borderStrong',
    relation: 'settings.general.appearance.style.text.relation',
  } as const satisfies Record<TextName, TranslationKey>;
  const FILL = {
    page: 'settings.general.appearance.style.fill.page',
    surface: 'settings.general.appearance.style.fill.surface',
    surfaceHover: 'settings.general.appearance.style.fill.surfaceHover',
    accentSoft: 'settings.general.appearance.style.fill.accentSoft',
    successSoft: 'settings.general.appearance.style.fill.successSoft',
    warningSoft: 'settings.general.appearance.style.fill.warningSoft',
    dangerSoft: 'settings.general.appearance.style.fill.dangerSoft',
    accent: 'settings.general.appearance.style.fill.accent',
    success: 'settings.general.appearance.style.fill.success',
    danger: 'settings.general.appearance.style.fill.danger',
    controlThumb: 'settings.general.appearance.style.fill.controlThumb',
  } as const satisfies Record<FillName, TranslationKey>;

  const theme = $derived(read.theme);
  const modes = $derived(
    MODES.map((mode) => ({
      mode,
      label: $t(
        mode === 'light'
          ? 'settings.general.appearance.style.dialog.light'
          : 'settings.general.appearance.style.dialog.dark',
      ),
      palette: palette(theme, mode),
      own: theme[mode] !== null,
      problems: worstPerText(findings(theme, mode)),
    })),
  );
  const hardToRead = $derived(modes.some((m) => m.problems.length > 0));

  // The one in use first: replacing it is what a theme's author does all day.
  const sameName = $derived.by(() => {
    if (styleState.list.kind !== 'ok') return null;
    const name = theme.name.toLowerCase();
    const same = styleState.list.entries.filter((e) => e.theme?.name.toLowerCase() === name);
    return same.find((e) => replacesTheOneInUse(e.id)) ?? same[0] ?? null;
  });
  let mode = $state<'replace' | 'both'>('replace');
  const replace = $derived(sameName !== null && mode === 'replace' ? sameName.id : null);
  const inUse = $derived(replacesTheOneInUse(replace));

  const LONGEST_LIST = 200;
  const unknown = $derived.by(() => {
    const all = read.unknown.join(', ');
    return all.length > LONGEST_LIST ? `${all.slice(0, LONGEST_LIST)}…` : all;
  });

  let running = $state<'use' | 'only' | null>(null);
  let error = $state<string | null>(null);

  async function add(use: boolean) {
    if (running !== null) return;
    running = use ? 'use' : 'only';
    error = null;
    try {
      const outcome = await addTheme(theme, { use, replace });
      if (outcome.kind === 'added') onClose();
      else if (outcome.kind === 'failed') error = outcome.error;
    } finally {
      running = null;
    }
    // The pressed button was disabled while it ran, so the focus had nowhere to come
    // back to. Gone with the dialog when the theme was added.
    await tick();
    if (document.activeElement === document.body) footer?.querySelector('button')?.focus();
  }
  let footer = $state<HTMLDivElement | undefined>();
</script>

<Modal
  ariaLabelledby="theme-import-title"
  {onClose}
  closeOnBackdrop={running === null}
  closeOnEscape={running === null}
  panelClass="w-[560px] max-w-full max-h-[85vh] overflow-y-auto p-5 flex flex-col gap-4"
  dataTestid="theme-import"
>
  <div class="flex flex-col gap-0.5">
    <DialogTitle id="theme-import-title">
      {$t('settings.general.appearance.style.dialog.title')}
    </DialogTitle>
    <p class="break-words text-sm text-primary">
      {theme.name}
      {#if theme.author}
        <span class="text-muted">
          {$t('settings.general.appearance.style.author', { author: theme.author })}
        </span>
      {/if}
    </p>
  </div>

  <div class="grid grid-cols-2 gap-3">
    {#each modes as m (m.mode)}
      <div class="flex flex-col gap-1">
        <span class="text-xs text-secondary">{m.label}</span>
        <ThemeSwatch palette={m.palette} shape={theme.shape} />
        {#if !m.own}
          <p class="text-xs text-muted">
            {$t('settings.general.appearance.style.dialog.oneMode')}
          </p>
        {/if}
      </div>
    {/each}
  </div>

  {#if hardToRead}
    <div class="flex flex-col gap-1 text-sm" data-testid="theme-import-findings">
      <p class="text-warning-text">
        {$t('settings.general.appearance.style.dialog.hardToRead')}
      </p>
      {#each modes.filter((m) => m.problems.length > 0) as m (m.mode)}
        <p class="text-xs font-medium text-primary">{m.label}</p>
        <ul class="list-disc pl-5 text-xs text-secondary">
          {#each m.problems as p (p.fg)}
            <li>
              {$t('settings.general.appearance.style.dialog.finding', {
                text: $t(TEXT[p.fg]),
                fill: $t(FILL[p.bg]),
                ratio: shownRatio(p.ratio),
                min: String(p.min),
              })}
            </li>
          {/each}
        </ul>
      {/each}
    </div>
  {:else}
    <p class="text-sm text-secondary">
      {$t('settings.general.appearance.style.dialog.readable')}
    </p>
  {/if}

  {#if unknown}
    <p class="break-words text-xs text-muted" data-testid="theme-import-unknown">
      {$t('settings.general.appearance.style.dialog.unknown', { names: unknown })}
    </p>
  {/if}

  {#if sameName}
    <fieldset class="flex flex-col gap-1" disabled={running !== null}>
      <legend class="mb-1 break-words text-sm text-primary">
        {$t('settings.general.appearance.style.dialog.sameName', { name: theme.name })}
      </legend>
      <label class="flex cursor-pointer items-center gap-2 text-sm text-primary">
        <input
          type="radio"
          name="theme-import-same-name"
          value="replace"
          bind:group={mode}
          data-testid="theme-import-replace"
        />
        {$t('settings.general.appearance.style.dialog.replace')}
      </label>
      <label class="flex cursor-pointer items-center gap-2 text-sm text-primary">
        <input
          type="radio"
          name="theme-import-same-name"
          value="both"
          bind:group={mode}
          data-testid="theme-import-both"
        />
        {$t('settings.general.appearance.style.dialog.keepBoth')}
      </label>
    </fieldset>
  {/if}

  <StatusMessage message={error} tone="danger" dataTestid="theme-import-error" />

  <div class="flex flex-wrap justify-end gap-2" bind:this={footer}>
    <button
      type="button"
      class="btn-secondary btn-sm"
      disabled={running !== null}
      onclick={onClose}
    >
      {$t('common.cancel')}
    </button>
    <!-- Replacing the theme in use shows it either way, so there is one button. -->
    {#if !inUse}
      <BusyButton
        class="btn-secondary btn-sm"
        busy={running === 'only'}
        disabled={running !== null}
        onclick={() => void add(false)}
        data-testid="theme-import-add-only"
      >
        {$t('settings.general.appearance.style.dialog.addOnly')}
      </BusyButton>
    {/if}
    <BusyButton
      class="btn-primary btn-sm"
      busy={running === 'use'}
      disabled={running !== null}
      onclick={() => void add(true)}
      data-testid="theme-import-add-use"
    >
      {inUse
        ? $t('settings.general.appearance.style.dialog.replaceInUse')
        : $t('settings.general.appearance.style.dialog.addAndUse')}
    </BusyButton>
  </div>
</Modal>
