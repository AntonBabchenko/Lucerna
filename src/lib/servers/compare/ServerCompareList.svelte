<script lang="ts">
  // The mods that differ between a profile and an own server, in three sections
  // with a checkbox per mod. The owner keeps the selection: it counts it on the
  // button and turns it into the change.
  import { t } from '$lib/i18n';
  import type { ModDifference } from '$lib/ipc/bindings';
  import { Icon } from '$lib/ui/icons';
  import { extraStartsOpen, keyOf } from './selection';

  let {
    difference,
    picked,
    disabled = false,
    onToggle,
  }: {
    difference: ModDifference;
    picked: ReadonlySet<string>;
    disabled?: boolean;
    onToggle: (key: string) => void;
  } = $props();

  const uid = $props.id();
  // The user's own choice wins; until then the list decides.
  let extraToggled = $state<boolean | null>(null);
  const extraOpen = $derived(extraToggled ?? extraStartsOpen(difference));
</script>

{#snippet badge()}
  <span class="shrink-0 rounded bg-warning-bg px-1.5 py-0.5 text-[11px] text-warning-text">
    {$t('servers.compare.named')}
  </span>
{/snippet}

{#snippet head(title: string, count: number, hint: string)}
  <span class="text-sm font-semibold text-primary">{title}</span>
  <span class="text-xs text-muted">{count}</span>
  <span class="ml-auto text-right text-xs text-muted">{hint}</span>
{/snippet}

{#snippet row(key: string, name: string, detail: string, named: boolean, neededBy: string[])}
  {@const noteId = `${uid}-${key}`}
  <li class="border-t border-border-subtle px-3 py-1 text-sm">
    <label class="flex min-h-6 items-center gap-2">
      <input
        type="checkbox"
        checked={picked.has(key)}
        {disabled}
        aria-describedby={neededBy.length > 0 ? noteId : undefined}
        data-testid={`compare-row-${key}`}
        onchange={() => onToggle(key)}
      />
      <span class="min-w-0 break-words text-primary">{name}</span>
      {#if named}{@render badge()}{/if}
      <span class="ml-auto text-right text-xs text-muted">{detail}</span>
    </label>
    {#if neededBy.length > 0}
      <p id={noteId} class="pb-0.5 pl-6 text-xs text-warning-text">
        {$t('servers.compare.neededBy', { names: neededBy.join(', ') })}
      </p>
    {/if}
  </li>
{/snippet}

<div
  class="max-h-[50vh] overflow-y-auto rounded border border-border-subtle bg-surface"
  data-testid="server-compare-list"
>
  {#if difference.missing.length > 0}
    <section aria-label={$t('servers.compare.missing')}>
      <div class="flex items-baseline gap-2 bg-subtle px-3 py-1.5">
        {@render head(
          $t('servers.compare.missing'),
          difference.missing.length,
          $t('servers.compare.missingHint'),
        )}
      </div>
      <ul>
        {#each difference.missing as m (m.server_sha1)}
          {@render row(
            keyOf.missing(m),
            m.name,
            [m.switched_off === null ? null : $t('servers.compare.switchOn'), m.version]
              .filter((x) => x !== null)
              .join(' · '),
            m.named,
            [],
          )}
        {/each}
      </ul>
    </section>
  {/if}

  {#if difference.different.length > 0}
    <section aria-label={$t('servers.compare.different')}>
      <div class="flex items-baseline gap-2 bg-subtle px-3 py-1.5">
        {@render head(
          $t('servers.compare.different'),
          difference.different.length,
          $t('servers.compare.differentHint'),
        )}
      </div>
      <ul>
        {#each difference.different as m (m.old_sha1)}
          {@render row(
            keyOf.different(m),
            m.name,
            $t('logs.repair.refusedMods.fromTo', { have: m.have, want: m.want }),
            m.named,
            [],
          )}
        {/each}
      </ul>
    </section>
  {/if}

  {#if difference.extra.length > 0}
    <section aria-label={$t('servers.compare.extra')}>
      <button
        type="button"
        class="flex w-full items-baseline gap-2 bg-subtle px-3 py-1.5 text-left"
        aria-expanded={extraOpen}
        data-testid="compare-extra-toggle"
        onclick={() => (extraToggled = !extraOpen)}
      >
        <Icon name={extraOpen ? 'chevronDown' : 'caret'} size={14} class="self-center text-muted" />
        {@render head(
          $t('servers.compare.extra'),
          difference.extra.length,
          $t('servers.compare.extraHint'),
        )}
      </button>
      {#if extraOpen}
        <ul>
          {#each difference.extra as m (m.sha1)}
            {@render row(
              keyOf.extra(m),
              m.name,
              [picked.has(keyOf.extra(m)) ? $t('servers.compare.switchOff') : null, m.version]
                .filter((x) => x !== null)
                .join(' · '),
              m.named,
              m.needed_by,
            )}
          {/each}
        </ul>
      {/if}
    </section>
  {/if}
</div>
