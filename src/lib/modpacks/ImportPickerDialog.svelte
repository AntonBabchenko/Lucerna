<script lang="ts">
  import type { ModpackFile, ModpackSummary, ModpackUnresolvable } from '$lib/ipc/bindings';
  import { formatSize } from '$lib/format/size';
  import { t } from '$lib/i18n';
  import { displayVersion } from '$lib/format/version';
  import Modal from '$lib/ui/Modal.svelte';
  import SelectAllCheckbox from '$lib/ui/SelectAllCheckbox.svelte';
  import { Icon } from '$lib/ui/icons';
  import { entryLink, LINK_LABEL } from '$lib/modpacks/manual/entry-view';
  import { openExternalHttps } from '$lib/ui/safe-open';
  import type { TranslationKey } from '$lib/i18n/keys.generated';

  // Modal that shows the parsed `ModpackSummary` and lets the user choose which
  // files to install. Every file starts CHECKED — importing a pack means "give
  // me the pack as the author shipped it" (matches the reference Modrinth App).
  // The user opts OUT of anything they don't want. Every checkbox is toggleable,
  // including files the author marked `required`; unchecking one raises a
  // non-blocking notice whose severity depends on the category (see
  // `requiredByCategory`). Unresolvable entries — files the backend cannot
  // auto-download — render as a red list with manual links.
  //
  // No IPC here. The owning view drives `modpack_import` when `onConfirm` fires
  // with the chosen sha1 list.

  let {
    summary,
    onCancel,
    onConfirm,
  }: {
    summary: ModpackSummary;
    onCancel: () => void;
    onConfirm: (selectedShas: string[]) => void;
  } = $props();

  // Unique sha1s across all files (FTB packs can repeat a sha1 across files).
  const allShas = $derived([...new Set(summary.files.map((f) => f.sha1))]);

  // Selection — Set keyed by sha1. Seeded (and re-seeded on pack change) below;
  // the initializer reads no reactive state, so it stays an empty set here.
  let selected = $state<Set<string>>(new Set());

  // Seed to "all checked" for the current pack, re-seeding whenever a different
  // pack is shown — the dialog can be reused without unmounting (parent swaps
  // `summary`), and a prior pack's selection must not leak in. `$effect.pre`
  // runs before paint, so the first render already shows everything checked (no
  // empty-then-fill flash). It reads only `summary`, so user toggles (which
  // write `selected`) never retrigger it; `seededFor` is a plain closure var
  // (not $state) gating the reseed without being reactive itself.
  let seededFor: ModpackSummary | null = null;
  $effect.pre(() => {
    if (seededFor !== summary) {
      seededFor = summary;
      selected = new Set(summary.files.map((f) => f.sha1));
    }
  });

  function toggle(sha: string) {
    // Re-assign so Svelte 5's $state reactivity picks up the change.
    const next = new Set(selected);
    if (next.has(sha)) next.delete(sha);
    else next.add(sha);
    selected = next;
  }

  const allSelected = $derived(allShas.length > 0 && allShas.every((s) => selected.has(s)));

  function toggleAll() {
    selected = allSelected ? new Set() : new Set(allShas);
  }

  // Deduplicated install payload.
  const selectedShas = $derived([
    ...new Set(summary.files.filter((f) => selected.has(f.sha1)).map((f) => f.sha1)),
  ]);

  const unresolvable: ModpackUnresolvable[] = $derived(summary.unresolvable);

  // A pack that lists no files has nothing to pick. It still installs what its
  // overrides bundle, or the mods it names for completing by hand; with neither
  // it has nothing to install. Mirrors `import::selection_refusal`.
  const listsFiles = $derived(summary.files.length > 0);

  // A friend's file can call a mod anything: what is shown is the file it is.
  const shownName = (f: { name: string; filename: string }) =>
    summary.share ? f.filename : f.name;
  const bundlesContent = $derived(summary.has_overrides || summary.has_client_overrides);
  const nothingToInstall = $derived(!listsFiles && unresolvable.length === 0 && !bundlesContent);

  // ── Category grouping ───────────────────────────────────────────────────
  type CategoryKey =
    | 'groupMods'
    | 'groupResourcepacks'
    | 'groupShaderpacks'
    | 'groupConfig'
    | 'groupScripts'
    | 'groupOther';

  function categorise(installPath: string): CategoryKey {
    const p = installPath.toLowerCase();
    if (p.startsWith('mods/')) return 'groupMods';
    if (p.startsWith('resourcepacks/')) return 'groupResourcepacks';
    if (p.startsWith('shaderpacks/')) return 'groupShaderpacks';
    if (p.startsWith('config/') || p.startsWith('defaultconfigs/')) return 'groupConfig';
    if (p.startsWith('kubejs/') || p.startsWith('scripts/')) return 'groupScripts';
    return 'groupOther';
  }

  const CATEGORY_ORDER: CategoryKey[] = [
    'groupMods',
    'groupResourcepacks',
    'groupShaderpacks',
    'groupConfig',
    'groupScripts',
    'groupOther',
  ];

  const GROUP_LABEL_KEY: Record<CategoryKey, TranslationKey> = {
    groupMods: 'modpacks.import.picker.groupMods',
    groupResourcepacks: 'modpacks.import.picker.groupResourcepacks',
    groupShaderpacks: 'modpacks.import.picker.groupShaderpacks',
    groupConfig: 'modpacks.import.picker.groupConfig',
    groupScripts: 'modpacks.import.picker.groupScripts',
    groupOther: 'modpacks.import.picker.groupOther',
  };

  // ── Unchecked-mandatory counters ────────────────────────────────────────
  // `env_client === 'required'` means "the author shipped this file as part of
  // the pack" — NOT "the game needs it to start". The .mrpack parser defaults
  // to `required` whenever a file carries no `env` object (most packs omit it
  // for non-mod files), and the FTB / ATLauncher formats have no per-file env
  // tags at all, so every one of their files arrives `required`. Treating that
  // as a launch risk told users a shaderpack could stop Minecraft from booting,
  // which is false.
  //
  // Only a dropped MOD can actually break the launch (a missing dependency
  // crashes on start). A shaderpack, resourcepack, config or script cannot — at
  // worst the pack no longer matches what the author shipped. So the counters
  // split by category and each drives its own banner. `groupOther` keeps the
  // soft wording: it is rarely launch-critical and we cannot tell which of its
  // files would be.
  //
  // Counted by distinct sha1, like `allShas` and `selectedShas` — FTB packs
  // repeat a sha1 across several install paths, and the checkboxes are keyed by
  // sha1, so one user click unchecks every row sharing it. Counting rows would
  // report "2 unchecked" for a single toggle over one piece of content.
  const requiredByCategory = $derived.by(() => {
    const mods = new Set<string>();
    const other = new Set<string>();
    for (const f of summary.files) {
      if (f.env_client !== 'required' || selected.has(f.sha1)) continue;
      if (categorise(f.install_path) === 'groupMods') mods.add(f.sha1);
      else other.add(f.sha1);
    }
    return { mods: mods.size, other: other.size };
  });

  interface FileGroup {
    key: CategoryKey;
    files: ModpackFile[];
    totalSize: number;
  }

  const fileGroups = $derived.by((): FileGroup[] => {
    const map = new Map<CategoryKey, ModpackFile[]>();
    for (const key of CATEGORY_ORDER) map.set(key, []);
    for (const f of summary.files) {
      map.get(categorise(f.install_path))!.push(f);
    }
    const result: FileGroup[] = [];
    for (const key of CATEGORY_ORDER) {
      const files = map.get(key)!;
      if (files.length === 0) continue;
      const totalSize = files.reduce((acc, f) => acc + (f.size ?? 0), 0);
      result.push({ key, files, totalSize });
    }
    return result;
  });
</script>

<Modal
  ariaLabelledby="import-picker-title"
  onClose={onCancel}
  panelClass="max-w-2xl w-full max-h-[80vh] flex flex-col"
>
  <header class="p-4 border-b">
    <h2 id="import-picker-title" class="text-lg font-semibold text-primary">{summary.name}</h2>
    <div class="text-sm text-muted">
      {displayVersion(summary.version)} ·
      {summary.share
        ? $t('friend.from')
        : summary.format === 'modrinth'
          ? 'Modrinth .mrpack'
          : summary.format === 'ftb'
            ? 'FTB'
            : summary.format === 'atlauncher'
              ? 'ATLauncher'
              : 'CurseForge .zip'}
      · MC {summary.game_version} · {summary.loader}{summary.loader_version
        ? ` ${summary.loader_version}`
        : ''}
    </div>
  </header>

  {#if summary.has_saves_in_overrides}
    <div
      class="m-4 p-3 bg-warning-bg border border-warning-text/30 rounded text-sm text-warning-text flex items-start gap-1.5"
    >
      <Icon name="warning" size={14} class="flex-shrink-0 mt-0.5" />
      <span>{$t('modpacks.import.picker.savesWarning')}</span>
    </div>
  {/if}

  {#if summary.share && summary.share.inside.length > 0}
    <div
      class="m-4 mb-0 p-3 bg-warning-bg border border-warning-text/30 rounded text-sm text-warning-text flex items-start gap-1.5"
      data-testid="picker-friend-inside"
    >
      <Icon name="warning" size={14} class="flex-shrink-0 mt-0.5" />
      <span>{$t('friend.update.inside', { names: summary.share.inside.join(', ') })}</span>
    </div>
  {/if}

  {#if listsFiles}
    <div class="px-4 pt-3 flex items-center justify-between text-sm">
      <span class="text-muted"
        >{$t('modpacks.import.picker.selectionCount', {
          selected: selectedShas.length,
          total: allShas.length,
        })}</span
      >
      <SelectAllCheckbox
        {allSelected}
        indeterminate={selectedShas.length > 0 && !allSelected}
        onToggle={() => toggleAll()}
        testid="picker-select-all"
      />
    </div>
  {:else if nothingToInstall}
    <p class="px-4 pt-3 text-sm text-muted">{$t('modpacks.import.picker.nothingToInstall')}</p>
  {:else if bundlesContent}
    <p class="px-4 pt-3 text-sm text-muted">{$t('modpacks.import.picker.bundledOnlyNotice')}</p>
  {/if}

  <div class="flex-1 overflow-y-auto p-4 space-y-2">
    {#each fileGroups as group (group.key)}
      {@const sizeStr = formatSize($t, group.totalSize)}
      <details open={group.key === 'groupMods'}>
        <summary
          class="font-medium text-sm text-primary cursor-pointer select-none list-none flex items-center gap-1 py-1"
        >
          <span class="disclosure-caret mr-1"><Icon name="caret" size={12} /></span>
          {#if sizeStr}
            {$t('modpacks.import.picker.groupHeader', {
              label: $t(GROUP_LABEL_KEY[group.key]),
              count: group.files.length,
              size: sizeStr,
            })}
          {:else}
            {$t('modpacks.import.picker.groupHeaderNoSize', {
              label: $t(GROUP_LABEL_KEY[group.key]),
              count: group.files.length,
            })}
          {/if}
        </summary>
        <ul class="space-y-1 mt-1 mb-2 pl-4">
          {#each group.files as f (f.install_path)}
            <li class="text-sm py-1 flex items-center">
              <input
                type="checkbox"
                checked={selected.has(f.sha1)}
                onchange={() => toggle(f.sha1)}
                class="mr-2"
                aria-label={$t('modpacks.import.picker.installModAriaLabel', {
                  name: shownName(f),
                })}
              />
              <span>{shownName(f)}</span>
              {#if f.env_client === 'required' && group.key === 'groupMods'}
                <span class="ml-2 text-[10px] uppercase tracking-wide text-placeholder"
                  >{$t('modpacks.import.picker.requiredBadge')}</span
                >
              {:else if f.env_client === 'optional'}
                <!-- `optional` is always an explicit author annotation (parsers
                     default absent env to `required`), so it renders in every
                     group; `required` stays mods-only — it implies launch risk. -->
                <span class="ml-2 text-[10px] uppercase tracking-wide text-placeholder"
                  >{$t('modpacks.import.picker.optionalBadge')}</span
                >
              {/if}
              <span class="ml-auto text-placeholder text-xs">{formatSize($t, f.size)}</span>
            </li>
          {/each}
        </ul>
      </details>
    {/each}

    {#if unresolvable.length > 0}
      <details>
        <summary
          class="font-medium text-sm text-primary cursor-pointer select-none list-none flex items-center gap-1 py-1"
        >
          <span class="disclosure-caret mr-1"><Icon name="caret" size={12} /></span>
          {$t('modpacks.import.picker.cannotAutoInstall', { count: unresolvable.length })}
        </summary>
        <ul class="space-y-1 mt-1 mb-2 pl-4">
          {#each unresolvable as u, i (i)}
            <!-- The same link Finish install offers: the file's own download page when the
                 source published one, so the user can already fetch the exact file. -->
            {@const link = entryLink(u)}
            <li class="text-sm py-1 flex items-center bg-danger-bg px-2 rounded">
              <span class="flex-1">{u.mod_name}</span>
              {#if link}
                <button
                  type="button"
                  onclick={() => void openExternalHttps(link.url)}
                  class="btn-link text-xs inline-flex items-center gap-1"
                  >{$t(LINK_LABEL[link.kind])}<Icon name="externalLink" size={12} /></button
                >
              {/if}
            </li>
          {/each}
        </ul>
        <p class="text-xs text-muted pl-4 mb-2">{$t('modpacks.manual.pickerAfter')}</p>
      </details>
    {/if}
  </div>

  <!--
    Persistent live region (the StatusMessage pattern, §10 of docs/DESIGN.md):
    the wrapper is always rendered so a screen reader announces a banner that
    appears *after* the dialog opened — a region mounted together with its own
    text is not reliably announced. StatusMessage itself is not reused here
    because it hardcodes the warning glyph and a plain `<p>`, neither of which
    fits the info-tone notice or the bordered warning box.
  -->
  <!-- Out of flow while it has nothing to say: an empty in-flow box takes a
       layout slot. Never hidden — the next notice must still be announced. -->
  <div
    role="status"
    aria-atomic="true"
    class:absolute={requiredByCategory.mods === 0 && requiredByCategory.other === 0}
  >
    {#if requiredByCategory.mods > 0}
      <div
        class="mx-4 mb-2 p-2 bg-warning-bg border border-warning-text/30 rounded text-xs text-warning-text flex items-start gap-1.5"
      >
        <Icon name="warning" size={12} class="flex-shrink-0 mt-0.5" />
        <span
          >{$t('modpacks.import.picker.requiredModsUncheckedWarning', {
            count: requiredByCategory.mods,
          })}</span
        >
      </div>
    {/if}

    {#if requiredByCategory.other > 0}
      <div class="mx-4 mb-2 p-2 text-xs text-muted flex items-start gap-1.5">
        <Icon name="info" size={12} class="flex-shrink-0 mt-0.5" />
        <span
          >{$t('modpacks.import.picker.otherFilesUncheckedNotice', {
            count: requiredByCategory.other,
          })}</span
        >
      </div>
    {/if}
  </div>

  <footer class="p-4 border-t flex justify-end gap-2">
    <button type="button" class="btn-secondary btn-sm" onclick={onCancel}
      >{$t('common.cancel')}</button
    >
    <!-- A pack that lists files needs one picked; one that lists none has
         nothing to pick and imports what it bundles, unless it has nothing. -->
    <button
      type="button"
      class="btn-primary btn-sm inline-flex items-center gap-1.5"
      disabled={(listsFiles && selectedShas.length === 0) || nothingToInstall}
      onclick={() => onConfirm(selectedShas)}
    >
      <Icon name="download" size={14} />
      {listsFiles
        ? $t('common.installCount', { count: selectedShas.length })
        : $t('common.install')}
    </button>
  </footer>
</Modal>
