<script lang="ts">
  // "Keep this theme?" over a preview of one with hard-to-read colours. The state
  // and its countdown live in style.svelte.ts, so this can be mounted once at the
  // page root and outlive the Settings tab that asked. Everything that is not
  // "Keep" — Escape, a click outside, no answer — goes back.
  import { t } from '$lib/i18n';
  import BusyButton from '$lib/ui/BusyButton.svelte';
  import DialogTitle from '$lib/ui/DialogTitle.svelte';
  import Modal from '$lib/ui/Modal.svelte';
  import { keepPreview, revertPreview, styleState } from './style.svelte';
  import { classicTokens } from './tokens';

  const preview = $derived(styleState.preview);

  // The second click of a double-click lands on the next mode's button, in the same
  // place: it is not an answer about a mode nobody has seen.
  function keep(e?: MouseEvent) {
    if ((e?.detail ?? 0) > 1) return;
    keepPreview();
  }
  // The question itself wears Classic: it is asked because the theme may be unreadable.
  const readable = $derived(
    preview
      ? Object.entries(classicTokens(preview.modes[preview.step]))
          .map(([token, value]) => `${token}:${value}`)
          .join(';')
      : '',
  );
</script>

{#if preview}
  <div class="contents text-primary" style={readable}>
    <Modal
      ariaLabelledby="style-preview-title"
      ariaDescribedby="style-preview-body"
      onClose={revertPreview}
      closeOnBackdrop={!preview.busy}
      closeOnEscape={!preview.busy}
      stepKey={preview.step}
      panelClass="w-[440px] p-5 flex flex-col gap-3"
      dataTestid="style-preview"
    >
      <DialogTitle id="style-preview-title">
        {$t('settings.general.appearance.style.preview.title')}
      </DialogTitle>
      <!-- Not a live region: a countdown read out every second would drown the rest. -->
      <div id="style-preview-body" class="flex flex-col gap-2 text-sm text-secondary">
        <p>
          {$t(
            preview.modes[preview.step] === 'dark'
              ? 'settings.general.appearance.style.preview.modeDark'
              : 'settings.general.appearance.style.preview.modeLight',
          )}
        </p>
        <p>
          {$t('settings.general.appearance.style.preview.body', { seconds: preview.secondsLeft })}
        </p>
      </div>
      <!-- Rebuilt per mode, so a second press of the same key cannot confirm a mode
         nobody has looked at: the focus moves to the panel (Modal's stepKey). -->
      {#key preview.step}
        <div class="mt-2 flex flex-wrap justify-end gap-2">
          <button
            type="button"
            class="btn-secondary btn-sm"
            disabled={preview.busy}
            onclick={revertPreview}
            data-testid="style-preview-back"
          >
            {$t('settings.general.appearance.style.preview.back')}
          </button>
          <BusyButton
            class="btn-primary btn-sm"
            busy={preview.busy}
            onclick={keep}
            data-testid="style-preview-keep"
          >
            {$t('settings.general.appearance.style.preview.keep')}
          </BusyButton>
        </div>
      {/key}
    </Modal>
  </div>
{/if}
