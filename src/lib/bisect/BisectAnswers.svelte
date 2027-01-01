<script lang="ts">
  // «What is already checked»: every answer so far, and the way back from the last one.
  import { t } from '$lib/i18n';
  import type { TranslationKey } from '$lib/i18n/keys.generated';
  import type { AnswerView, Said } from '$lib/ipc/bindings';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import { ANSWER_STEP } from './bisect-view';

  let {
    answers,
    canUndo,
    busy,
    onUndo,
  }: {
    answers: AnswerView[];
    canUndo: boolean;
    busy: boolean;
    onUndo: () => void;
  } = $props();

  const SAID: Record<Said, TranslationKey> = {
    problem: 'bisect.answers.problem',
    no_problem: 'bisect.answers.noProblem',
    dont_count: 'bisect.answers.dontCount',
  };
</script>

{#if answers.length > 0}
  <details class="text-sm text-secondary" data-testid="bisect-answers">
    <summary class="cursor-pointer">
      {$t('bisect.answers.title', { count: answers.length })}
    </summary>
    <ol class="mt-2 flex max-h-40 flex-col gap-1 overflow-y-auto pr-1">
      {#each answers as a, i (i)}
        <li class="flex gap-2">
          <span class="w-5 shrink-0 text-right tabular-nums text-muted">{i + 1}.</span>
          <span class="min-w-0">
            {$t(ANSWER_STEP[a.step], { on: a.on })}
            <span class={a.said === 'problem' ? 'text-danger' : 'text-secondary'}>
              {$t(a.auto ? 'bisect.answers.problemAuto' : SAID[a.said])}
            </span>
          </span>
        </li>
      {/each}
    </ol>
    {#if canUndo}
      <BusyButton
        {busy}
        class="btn-secondary btn-xs mt-2"
        onclick={onUndo}
        data-testid="bisect-undo">{$t('bisect.answers.undo')}</BusyButton
      >
    {/if}
  </details>
{/if}
