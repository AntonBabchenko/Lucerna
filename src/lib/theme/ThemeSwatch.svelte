<script lang="ts">
  // A small mock of the app in a palette of its own, for the import dialog: what
  // the file would look like, before anything on the page changes. Decorative —
  // the dialog says in words what matters.
  import type { Shape } from '$lib/ipc/bindings';
  import { t } from '$lib/i18n';
  import type { ColorName, Palette } from './tokens';

  let { palette, shape }: { palette: Palette; shape: Shape } = $props();

  const c = (name: ColorName) => `rgb(${palette[name]})`;
  const radius = $derived(shape.corners === 'square' ? '0' : '6px');
  const bevel = $derived(
    shape.buttons === 'raised'
      ? 'inset 1px 1px 0 rgb(255 255 255 / 0.25), inset -1px -2px 0 rgb(0 0 0 / 0.28)'
      : 'none',
  );
  // Drawn at 16 px, where Tiny5 is sharp: the font scales itself by 1.5.
  const heading = $derived(
    shape.heading_font === 'pixel'
      ? "font-family:'Tiny5', system-ui, sans-serif;font-size:calc(1rem / 1.5);font-synthesis:none"
      : '',
  );
</script>

<div
  class="border p-2 text-xs"
  style="background:{c('page')};border-color:{c('borderEmphasis')};border-radius:{radius}"
  aria-hidden="true"
>
  <div
    class="flex flex-col gap-1.5 border p-2"
    style="background:{c('surface')};border-color:{c('border')};border-radius:{radius}"
  >
    <span class="font-semibold" style="color:{c('text')};{heading}">Lucerna</span>
    <span style="color:{c('textSecondary')}">
      {$t('settings.general.appearance.style.dialog.sample')}
      <span style="color:{c('textMuted')}">
        {$t('settings.general.appearance.style.dialog.sampleMuted')}
      </span>
    </span>
    <span class="flex gap-1.5">
      {#each [['accent', 'onAccent'], ['success', 'onSuccess'], ['danger', 'onDanger']] as const as [fill, label] (fill)}
        <span
          class="px-2 py-0.5 font-medium"
          style="background:{c(fill)};color:{c(label)};border-radius:{radius};box-shadow:{bevel}"
        >
          Aa
        </span>
      {/each}
    </span>
  </div>
</div>
