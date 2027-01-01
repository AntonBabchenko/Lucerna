<!--
  The header of one section of the installed list (spec 2027-01-01-mod-groups §3.3): select the
  section, open or close it, its counts, and for a group of the user's the switch for the whole
  group and its menu. Presentational: the view owns the sections and every operation.

  Under a search or a chip (`filtering`) the title is plain text: every section is open then, and a
  caret that cannot close anything would lie.
-->
<script lang="ts">
  import { t } from '$lib/i18n';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import { Icon } from '$lib/ui/icons';
  import type { ContextMenuItem } from '$lib/ui/menu-item';
  import OverflowMenu from '$lib/ui/OverflowMenu.svelte';
  import { tooltip } from '$lib/ui/tooltip';
  import type { Section } from './mod-sections';

  let {
    section,
    name,
    hint = '',
    open,
    filtering,
    selectedCount,
    busy,
    switching = false,
    first = false,
    last = false,
    onToggleOpen,
    onSelectAll,
    onSwitch,
    onRename,
    onMove,
    onDelete,
  }: {
    section: Section<unknown>;
    /** Already localized, or the user's own name. */
    name: string;
    /** More about the section, on its title (the pack's name). */
    hint?: string;
    open: boolean;
    filtering: boolean;
    /** How many of its matching rows are selected. */
    selectedCount: number;
    /** Any mod operation runs. */
    busy: boolean;
    /** This group's own switch runs. */
    switching?: boolean;
    first?: boolean;
    last?: boolean;
    onToggleOpen: () => void;
    onSelectAll: (checked: boolean) => void;
    /** Switch the whole group: on unless every mod of it is on. */
    onSwitch: (enable: boolean) => void;
    onRename: () => void;
    onMove: (direction: 'up' | 'down') => void;
    onDelete: () => void;
  } = $props();

  const shown = $derived(section.rows.length);
  const allSelected = $derived(shown > 0 && selectedCount === shown);
  const offText = $derived(
    section.off === 0
      ? ''
      : section.off === section.total && section.total > 1
        ? $t('mods.groups.allOff')
        : $t('mods.groups.off', { count: section.off }),
  );
  const countText = $derived(
    [
      shown === section.total
        ? String(section.total)
        : $t('mods.groups.matches', { shown, total: section.total }),
      offText,
    ]
      .filter(Boolean)
      .join(' · '),
  );
  const enable = $derived(section.off > 0);
  const menu = $derived<ContextMenuItem[]>([
    { label: $t('mods.groups.rename'), icon: 'edit', onSelect: onRename },
    {
      label: $t('mods.groups.up'),
      icon: 'chevronUp',
      disabled: first,
      disabledReason: $t('mods.groups.atTop'),
      onSelect: () => onMove('up'),
    },
    {
      label: $t('mods.groups.down'),
      icon: 'chevronDown',
      disabled: last,
      disabledReason: $t('mods.groups.atBottom'),
      onSelect: () => onMove('down'),
    },
    {
      label: $t('mods.groups.delete'),
      icon: 'trash',
      danger: true,
      separatorBefore: true,
      onSelect: onDelete,
    },
  ]);
</script>

<div
  class="flex items-center gap-2 border-b border-border-subtle bg-subtle min-h-9 py-0.5 pl-4 pr-3 text-sm"
  data-mod-section={section.key}
>
  <input
    type="checkbox"
    class="flex-shrink-0"
    checked={allSelected}
    indeterminate={selectedCount > 0 && !allSelected}
    disabled={shown === 0}
    aria-label={$t('mods.groups.selectAll', { name })}
    onchange={(e) => onSelectAll((e.currentTarget as HTMLInputElement).checked)}
  />
  <h3 class="min-w-0 font-medium text-primary" data-section-title>
    {#if filtering}
      <span class="block truncate" use:tooltip={{ text: hint, describe: false }}>{name}</span>
    {:else}
      <button
        type="button"
        class="flex max-w-full items-center gap-1 rounded text-left"
        aria-expanded={open}
        use:tooltip={hint}
        onclick={onToggleOpen}
      >
        <Icon name={open ? 'chevronDown' : 'caret'} class="flex-shrink-0" />
        <span class="truncate">{name}</span>
      </button>
    {/if}
  </h3>
  <span class="whitespace-nowrap text-xs text-muted" data-testid="mod-section-count"
    >{countText}</span
  >
  <span class="flex-1"></span>
  {#if section.group}
    {#if section.total > 0}
      <span class="inline-flex flex-shrink-0" data-section-power>
        <BusyButton
          class="btn-ghost btn-xs whitespace-nowrap"
          busy={switching}
          disabled={busy}
          onclick={() => onSwitch(enable)}
        >
          <Icon name="power" />
          {enable
            ? $t('mods.groups.enable', { count: section.off })
            : $t('mods.groups.disable', { count: section.total })}
        </BusyButton>
      </span>
    {/if}
    <OverflowMenu items={menu} ariaLabel={$t('mods.groups.menu', { name })} />
  {/if}
</div>
