<script lang="ts">
  // The Overview card: when the last file for a friend was saved, and whether
  // the set has changed since, which is when the friend needs a new one.
  import { commands } from '$lib/ipc/bindings';
  import type { FriendStatus } from '$lib/ipc/bindings';
  import { formatDate } from '$lib/format/date-time';
  import { locale, t } from '$lib/i18n';
  import { formatError } from '$lib/ipc/format-error';

  let {
    instanceId,
    refresh,
    onOpen,
  }: {
    instanceId: string;
    /** Moves when the instance's mods or versions may have changed. */
    refresh: string;
    onOpen: () => void;
  } = $props();

  let answer = $state<{ for: string; status: FriendStatus | null; error: string | null } | null>(
    null,
  );
  let asked = 0;

  $effect(() => {
    void refresh;
    const id = instanceId;
    const seq = ++asked;
    void (async () => {
      const r = await commands.friendStatus(id);
      if (seq !== asked) return;
      answer =
        r.status === 'ok'
          ? { for: id, status: r.data, error: null }
          : { for: id, status: null, error: formatError(r.error) };
    })();
  });

  const now = $derived(answer?.for === instanceId ? answer : null);
  const changes = $derived.by(() => {
    const s = now?.status;
    if (!s?.last) return [];
    return [
      s.added > 0 ? $t('friend.card.added', { count: s.added }) : '',
      s.removed > 0 ? $t('friend.card.removed', { count: s.removed }) : '',
      s.updated > 0 ? $t('friend.card.updated', { count: s.updated }) : '',
      s.version_changed ? $t('friend.card.versionChanged') : '',
    ].filter((part) => part !== '');
  });
  function day(ms: number): string {
    const thisYear = new Date(ms).getFullYear() === new Date().getFullYear();
    return formatDate($locale, ms, {
      day: 'numeric',
      month: 'long',
      year: thisYear ? undefined : 'numeric',
    });
  }
</script>

<div
  class="rounded-xl border border-border-subtle bg-surface p-3.5 flex flex-col gap-2"
  data-ui="card"
  data-testid="overview-friend"
>
  <div class="text-[10px] uppercase tracking-wider text-muted">{$t('friend.title')}</div>
  {#if now?.error}
    <p class="text-sm text-danger">{now.error}</p>
  {:else if now?.status?.last}
    <p class="text-sm text-secondary">
      {$t('friend.card.last', { date: day(now.status.last.at_unix_ms ?? 0) })}
    </p>
    {#if changes.length > 0}
      <p class="text-sm text-warning-text" data-testid="overview-friend-changed">
        {$t('friend.card.changed', { changes: changes.join(', ') })}
      </p>
    {/if}
  {:else if now?.status}
    <p class="text-sm text-muted">{$t('friend.card.none')}</p>
  {/if}
  <div class="flex gap-2 pt-1 mt-auto">
    <button
      type="button"
      class="btn-secondary btn-sm"
      data-testid="overview-friend-open"
      onclick={onOpen}
    >
      {$t('friend.card.open')}
    </button>
  </div>
</div>
