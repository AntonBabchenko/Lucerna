<script lang="ts">
  // The search for the mod that breaks the game, one step at a time (spec 2027-01-01 §9). Closing
  // it changes nothing: the search is kept until «End the search», which deletes the copy.
  //
  // Focus (DESIGN §8): a step replaces the buttons of the one before, so `stepKey` names everything
  // that can — the panel takes the focus whenever a change left it nowhere.
  import { formatSize } from '$lib/format/size';
  import { t } from '$lib/i18n';
  import type { BisectMod, Said, Symptom } from '$lib/ipc/bindings';
  import { modBrowserNav } from '$lib/settings/state.svelte';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import ConfirmDialog from '$lib/ui/ConfirmDialog.svelte';
  import DialogTitle from '$lib/ui/DialogTitle.svelte';
  import Modal from '$lib/ui/Modal.svelte';
  import Spinner from '$lib/ui/Spinner.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import BisectAnswers from './BisectAnswers.svelte';
  import BisectResult from './BisectResult.svelte';
  import BisectStart from './BisectStart.svelte';
  import { launchOf, progressOf, questionView, screenFor, STEP_TEXT } from './bisect-view';
  import {
    answerBisect,
    askPartner,
    asksGameClosed,
    beginBisect,
    bisectError,
    bisectState,
    bisectWork,
    cancelGameClosed,
    finishBisect,
    launchBisect,
    refreshBisect,
    stopTestGame,
    undoBisect,
  } from './bisect.svelte';

  let {
    instanceId,
    instanceName,
    showsMods,
    onClose,
    onOpenLogs,
  }: {
    instanceId: string;
    instanceName: string | null;
    /** The mod list on screen is this instance's. */
    showsMods: boolean;
    onClose: () => void;
    onOpenLogs: () => void;
  } = $props();

  const titleId = `bisect-title-${crypto.randomUUID()}`;

  const found = $derived(bisectState(instanceId));
  const search = $derived(found?.kind === 'search' ? found.search : null);
  const phase = $derived(search?.phase ?? null);
  const launch = $derived(phase === null ? null : launchOf(phase));
  const working = $derived(bisectWork(instanceId));
  const busy = $derived(working !== null);
  const error = $derived(bisectError(instanceId));
  const screen = $derived(screenFor(found, working?.kind === 'copying'));
  const progress = $derived(launch === null ? null : progressOf(launch));
  const question = $derived(
    search !== null && phase?.kind === 'question'
      ? {
          ...questionView(phase.question, search.symptom, phase.launch.step),
          crash: phase.crash,
        }
      : null,
  );
  const copied = $derived.by(() => {
    const done = working?.progress?.done ?? 0;
    const total = working?.progress?.total ?? 0;
    return total > 0 && done < total
      ? { done, total, percent: Math.min(100, Math.round((done / total) * 100)) }
      : null;
  });
  const stepKey = $derived([screen, launch?.number, working?.kind, error].join('|'));

  let confirmEnd = $state(false);

  async function begin(symptom: Symptom, world: string | null): Promise<void> {
    await beginBisect(instanceId, symptom, world);
  }

  function answer(said: Said): void {
    void answerBisect(instanceId, said);
  }

  /** «With all mods on it did not show»: the same launch once more. */
  async function repeatFirst(): Promise<void> {
    if (await undoBisect(instanceId)) await launchBisect(instanceId);
  }

  function end(): void {
    // A result has been read and an unreadable search has nothing to lose: only answers that lead
    // somewhere are worth a question.
    if ((screen === 'ready' || screen === 'question') && (search?.answers.length ?? 0) > 0) {
      confirmEnd = true;
      return;
    }
    void endNow();
  }

  async function endNow(): Promise<void> {
    if (await finishBisect(instanceId)) onClose();
    confirmEnd = false;
  }

  function showMod(mod: BisectMod): void {
    modBrowserNav.value = { view: 'installed', locate: { sha1: mod.sha1, name: mod.name } };
    onClose();
  }
</script>

<Modal
  ariaLabelledby={titleId}
  {onClose}
  {stepKey}
  closeOnBackdrop={false}
  panelClass="w-[560px] max-w-full max-h-[85vh] overflow-y-auto p-5 flex flex-col gap-4"
  dataTestid="bisect-dialog"
>
  <DialogTitle id={titleId}>{$t('bisect.title')}</DialogTitle>

  {#if launch && progress && search && screen !== 'start'}
    <div class="flex flex-col gap-1" data-testid="bisect-progress">
      <div class="flex flex-wrap justify-between gap-x-4 text-xs text-secondary">
        <span>{$t('bisect.progress.launch', { number: launch.number, total: progress.total })}</span
        >
        <span>
          {$t('bisect.progress.suspicion', { count: launch.suspicion, total: search.mods })}
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={$t('bisect.progress.label')}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={progress.percent}
        class="h-2 overflow-hidden rounded bg-subtle"
      >
        <div class="h-full bg-accent" style="width: {progress.percent}%"></div>
      </div>
    </div>
  {/if}

  {#if screen === 'loading'}
    {#if error === null}
      <Spinner labelPlacement="right" label={$t('common.loading')} class="text-secondary" />
    {:else}
      <StatusMessage message={error} tone="danger" dataTestid="bisect-error" />
      <div class="flex justify-end gap-2">
        <button type="button" class="btn-secondary btn-sm" onclick={onClose}>
          {$t('common.close')}
        </button>
        <button
          type="button"
          class="btn-primary btn-sm"
          onclick={() => void refreshBisect(instanceId)}>{$t('bisect.retry')}</button
        >
      </div>
    {/if}
  {:else if screen === 'start'}
    <BisectStart {instanceId} {error} onStart={begin} {onClose} {onOpenLogs} />
  {:else if screen === 'preparing'}
    <div class="flex flex-col gap-2 text-sm text-secondary">
      <Spinner
        size="sm"
        labelPlacement="right"
        label={$t(copied || launch === null ? 'bisect.preparing.copying' : 'bisect.preparing.game')}
      />
      {#if copied}
        <div class="flex items-center gap-2">
          <div
            role="progressbar"
            aria-label={$t('bisect.preparing.copying')}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={copied.percent}
            class="h-2 flex-1 overflow-hidden rounded bg-subtle"
          >
            <div class="h-full bg-accent" style="width: {copied.percent}%"></div>
          </div>
          <span class="shrink-0 text-xs tabular-nums text-muted" aria-hidden="true">
            {$t('bisect.preparing.bytes', {
              done: formatSize($t, copied.done) || '0',
              total: formatSize($t, copied.total),
            })}
          </span>
        </div>
      {/if}
      <p>{$t('bisect.preparing.canClose')}</p>
    </div>
    <div class="flex justify-end">
      <button type="button" class="btn-secondary btn-sm" onclick={onClose}>
        {$t('bisect.hide')}
      </button>
    </div>
  {:else if search}
    {#if launch && (screen === 'ready' || screen === 'running')}
      <div class="flex flex-col gap-2 text-sm text-secondary" data-testid="bisect-step">
        {#if phase?.kind === 'ready' && phase.interrupted}
          <p class="text-warning-text">{$t('bisect.ready.interrupted')}</p>
        {/if}
        <p>{$t(STEP_TEXT[launch.step], { on: launch.on, total: search.mods })}</p>
        <p>
          {$t(search.symptom === 'crash' ? 'bisect.play.crash' : 'bisect.play.misbehaves')}
        </p>
        {#if search.world !== null}
          <p>{$t('bisect.play.world', { world: search.world })}</p>
        {/if}
      </div>
    {/if}
    {#if question}
      <div class="flex flex-col gap-3" data-testid="bisect-question">
        <p class="text-sm text-primary">{$t(question.text)}</p>
        {#if question.crash}
          <p
            class="max-h-24 overflow-y-auto break-words rounded bg-subtle px-3 py-2 font-mono text-xs text-secondary"
            data-testid="bisect-crash"
          >
            {question.crash}
          </p>
        {/if}
        <div class="flex flex-wrap gap-2">
          {#each question.options as o (o.said)}
            <BusyButton
              {busy}
              class={o.primary ? 'btn-primary btn-sm' : 'btn-secondary btn-sm'}
              onclick={() => answer(o.said)}
              data-testid="bisect-said-{o.said}">{$t(o.label)}</BusyButton
            >
          {/each}
        </div>
        <p class="text-xs text-muted">
          {$t('bisect.question.unsure')}
          <button
            type="button"
            class="btn-tertiary btn-xs"
            aria-disabled={busy}
            onclick={() => void launchBisect(instanceId)}
            data-testid="bisect-again">{$t('bisect.question.again')}</button
          >
        </p>
      </div>
    {/if}
    {#if phase?.kind === 'end'}
      <BisectResult
        {instanceId}
        {instanceName}
        {search}
        end={phase.end}
        {busy}
        onAskPartner={() => void askPartner(instanceId)}
        onRepeatFirst={() => void repeatFirst()}
        onStartOver={() => void finishBisect(instanceId)}
        onShowMod={showsMods ? showMod : null}
      />
    {/if}
    {#if screen === 'changed'}
      <p class="text-sm text-secondary">{$t('bisect.changed')}</p>
    {/if}
    {#if screen !== 'changed' && screen !== 'running'}
      <BisectAnswers
        answers={search.answers}
        canUndo={search.can_undo}
        {busy}
        onUndo={() => void undoBisect(instanceId)}
      />
    {/if}
  {:else if screen === 'unreadable'}
    <p class="text-sm text-secondary">{$t('bisect.unreadable')}</p>
  {/if}

  {#if found !== null && !['loading', 'start', 'preparing'].includes(screen)}
    <StatusMessage message={error} tone="danger" dataTestid="bisect-error" />
    <div class="flex flex-wrap justify-end gap-2">
      {#if screen === 'running'}
        <BusyButton
          {busy}
          class="btn-secondary btn-sm"
          onclick={() => void stopTestGame(instanceId)}
          data-testid="bisect-stop">{$t('bisect.running.stop')}</BusyButton
        >
        <button type="button" class="btn-secondary btn-sm" onclick={onClose}>
          {$t('bisect.hide')}
        </button>
      {:else}
        <BusyButton {busy} class="btn-secondary btn-sm" onclick={end} data-testid="bisect-end"
          >{$t(
            screen === 'unreadable' || screen === 'changed' || screen === 'result'
              ? 'bisect.endAndDelete'
              : 'bisect.end',
          )}</BusyButton
        >
        <button type="button" class="btn-secondary btn-sm" onclick={onClose}>
          {$t(screen === 'ready' || screen === 'question' ? 'bisect.later' : 'common.close')}
        </button>
        {#if screen === 'ready' && launch}
          <button
            type="button"
            class="btn-primary btn-sm"
            data-autofocus
            aria-disabled={busy}
            onclick={() => void launchBisect(instanceId)}
            data-testid="bisect-launch"
            >{$t('bisect.ready.launch', { number: launch.number })}</button
          >
        {/if}
      {/if}
    </div>
  {/if}
</Modal>

{#if asksGameClosed(instanceId)}
  <ConfirmDialog
    title={$t('launch.settingsSync.closedTitle')}
    bodyText={$t('bisect.askClosed')}
    confirmLabel={$t('launch.settingsSync.itsClosed')}
    onCancel={() => cancelGameClosed(instanceId)}
    onConfirm={() => void launchBisect(instanceId, true)}
  />
{/if}
{#if confirmEnd}
  <ConfirmDialog
    title={$t('bisect.confirmEnd.title')}
    bodyText={$t('bisect.confirmEnd.body')}
    confirmLabel={$t('bisect.end')}
    {busy}
    onCancel={() => (confirmEnd = false)}
    onConfirm={() => void endNow()}
  />
{/if}
