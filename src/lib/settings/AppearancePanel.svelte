<script lang="ts">
  // Settings → Appearance. Theme, style, interface language, the two icon effects,
  // sidebar buttons. All persist via their own stores (setThemePref /
  // chooseStyle / setLocalePref / rainbowFx.set / iconZoomFx.set) — never through
  // appSettingsSetGeneral. Every block opens with the shared h3 recipe
  // (DESIGN §3); the theme picker is a SegmentedControl named by the block
  // heading's text and described by the hint under it.
  import { onMount } from 'svelte';
  import { commands, type ThemePreference } from '$lib/ipc/bindings';
  import { AVAILABLE_LOCALES, t } from '$lib/i18n';
  import { BUNDLED_LOCALES, SYSTEM_LOCALES } from '$lib/i18n/dictionaries';
  import { getOsLang, pickerValue, resolveLocale } from '$lib/i18n/resolve';
  import { langPref, setLocalePref } from '$lib/i18n/state.svelte';
  import Select from '$lib/ui/Select.svelte';
  import SegmentedControl from '$lib/ui/SegmentedControl.svelte';
  import { resolvedThemeOrNull, setThemePref, themeState } from '$lib/theme/state.svelte';
  import StylePicker from '$lib/theme/StylePicker.svelte';
  import { rainbowFx } from '$lib/fx/rainbow-fx.svelte';
  import { iconZoomFx } from '$lib/fx/icon-zoom-fx.svelte';
  import { SIDEBAR_BUTTONS } from '$lib/layout/sidebar-buttons';
  import { isVisible, setHidden } from '$lib/layout/sidebar-buttons.svelte';
  import { saveFailure } from '$lib/settings/app-settings.svelte';
  import StatusMessage from '$lib/ui/StatusMessage.svelte';
  import SettingsField from './SettingsField.svelte';
  import { languageOptions } from './language-options';

  // "System" names what it resolves to: the OS language when a bundled
  // translation of it is at least SYSTEM_LOCALE_MIN_PERCENT complete, English
  // otherwise. The rule is deterministic, not a guess, so the result is always
  // true to name, EXCEPT when the OS language could not be read at all (''),
  // where saying "currently English" would imply Lucerna found out the OS is
  // English.
  const systemLanguageLabel = $derived.by(() => {
    const base = $t('settings.general.appearance.languageSystem');
    const os = getOsLang();
    if (os === '') return base;
    const code = resolveLocale('system', AVAILABLE_LOCALES, os, SYSTEM_LOCALES);
    return $t('settings.general.appearance.systemResolved', {
      system: base,
      value: BUNDLED_LOCALES.find((l) => l.code === code)?.endonym ?? code,
    });
  });

  // Same shape for the theme hint, which carries the suffix instead of the
  // option label (the segmented control's option names stay one word each).
  const themeResolvedSuffix = $derived.by(() => {
    if (themeState.pref !== 'system') return null;
    const r = resolvedThemeOrNull();
    if (r === null) return null;
    return $t(
      r === 'dark'
        ? 'settings.general.appearance.currentlyDark'
        : 'settings.general.appearance.currentlyLight',
    );
  });

  // The sidebar force-shows "Add account" while there is no account, so an
  // untick here would look broken. Three states, not two: only a list we have
  // actually read and found empty claims the override. A list we could not read
  // claims nothing — omitting an explanation is less wrong than asserting a
  // reason that may not apply, and the checkbox works either way.
  let accountsKnown = $state<'loading' | 'empty' | 'some' | 'unknown'>('loading');
  onMount(async () => {
    try {
      const r = await commands.listAccounts();
      accountsKnown = r.status === 'ok' ? (r.data.length === 0 ? 'empty' : 'some') : 'unknown';
    } catch {
      // An IPC-level failure is the same "could not tell" as a typed error.
      accountsKnown = 'unknown';
    }
  });

  // Every bundled language by its own name; a partial one says how much is
  // translated. A saved language that is no longer shipped shows as System,
  // which is what it resolves to (pickerValue), never as an empty box.
  const languageOptionList = $derived(languageOptions(BUNDLED_LOCALES, systemLanguageLabel, $t));

  // testId per option keeps the `theme-<pref>` ids the tests and the save-failure
  // suite query.
  const themeOptions = $derived([
    {
      value: 'system',
      label: $t('settings.general.appearance.themeSystem'),
      testId: 'theme-system',
    },
    { value: 'light', label: $t('settings.general.appearance.themeLight'), testId: 'theme-light' },
    { value: 'dark', label: $t('settings.general.appearance.themeDark'), testId: 'theme-dark' },
  ]);
</script>

<section class="flex flex-col gap-6">
  <SettingsField anchor="appearance.theme">
    <div class="flex flex-col gap-2">
      <h3 class="font-medium text-sm text-primary">{$t('settings.general.appearance.theme')}</h3>
      <SegmentedControl
        variant="boxed"
        ariaLabel={$t('settings.general.appearance.theme')}
        describedby={themeState.pref === 'system' ? 'appearance-theme-hint' : undefined}
        options={themeOptions}
        value={themeState.pref}
        onChange={(v) => void setThemePref(v as ThemePreference)}
      />
      <!-- A refused save snaps the pick back; this line says why, here. -->
      <StatusMessage dataTestid="save-failure-theme" message={saveFailure('theme')} tone="danger" />
      <!-- Like the Game and Help pickers, the hint explains the chosen option:
           System needs saying what it follows; Light and Dark say it by name. -->
      {#if themeState.pref === 'system'}
        <p id="appearance-theme-hint" class="text-xs text-muted">
          {$t('settings.general.appearance.themeHint')}
          {#if themeResolvedSuffix}{themeResolvedSuffix}{/if}
        </p>
      {/if}
    </div>
  </SettingsField>

  <SettingsField anchor="appearance.style">
    <StylePicker />
  </SettingsField>

  <SettingsField anchor="appearance.language">
    <div class="flex flex-col gap-2">
      <h3 class="font-medium text-sm text-primary">{$t('settings.general.appearance.language')}</h3>
      <Select
        class="text-sm"
        dataTestid="language-select"
        ariaLabel={$t('settings.general.appearance.language')}
        value={pickerValue(langPref.value, AVAILABLE_LOCALES)}
        options={languageOptionList}
        onChange={(v) => void setLocalePref(String(v))}
      />
      <StatusMessage
        dataTestid="save-failure-language"
        message={saveFailure('language')}
        tone="danger"
      />
    </div>
  </SettingsField>

  <div class="flex flex-col gap-3">
    <h3 class="font-medium text-sm text-primary">
      {$t('settings.general.appearance.effectsTitle')}
    </h3>
    <SettingsField anchor="appearance.rainbowIcons">
      <label class="flex items-start gap-2 cursor-pointer">
        <input
          type="checkbox"
          class="mt-0.5"
          checked={rainbowFx.enabled}
          onchange={(e) => rainbowFx.set(e.currentTarget.checked)}
          data-testid="rainbow-icons-toggle"
        />
        <span class="flex-1">
          <span class="text-sm text-primary">{$t('settings.general.appearance.rainbowIcons')}</span>
          <span class="block text-xs text-muted">
            {$t('settings.general.appearance.rainbowIconsDescription')}
          </span>
        </span>
      </label>
    </SettingsField>

    <SettingsField anchor="appearance.iconZoom">
      <label class="flex items-start gap-2 cursor-pointer">
        <input
          type="checkbox"
          class="mt-0.5"
          checked={iconZoomFx.enabled}
          onchange={(e) => iconZoomFx.set(e.currentTarget.checked)}
          data-testid="icon-zoom-toggle"
        />
        <span class="flex-1">
          <span class="text-sm text-primary">{$t('settings.general.appearance.iconZoom')}</span>
          <span class="block text-xs text-muted">
            {$t('settings.general.appearance.iconZoomDescription')}
          </span>
        </span>
      </label>
    </SettingsField>
  </div>

  <SettingsField anchor="appearance.sidebarButtons">
    <!-- A fieldset whose legend wraps the h3: each box reads "Mods, checkbox —
         Sidebar buttons" and the block stays in heading navigation (10b §10). -->
    <fieldset class="flex flex-col gap-2">
      <legend class="mb-1">
        <h3 class="font-medium text-sm text-primary">
          {$t('settings.general.appearance.sidebarButtons.title')}
        </h3>
      </legend>
      <p class="text-xs text-muted">
        {$t('settings.general.appearance.sidebarButtons.description')}
      </p>
      <!-- Hiding these three removes the only way into their feature; Gallery
           keeps a per-instance surface, so it is named with that qualifier. -->
      <p class="text-xs text-muted" data-testid="sidebar-one-way-note">
        {$t('settings.general.appearance.sidebarButtons.oneWayNote')}
      </p>
      {#each SIDEBAR_BUTTONS as b (b.id)}
        <label class="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            checked={isVisible(b.id)}
            onchange={(e) => void setHidden(b.id, !e.currentTarget.checked)}
            data-testid="sidebar-button-toggle-{b.id}"
          />
          <span class="text-sm text-primary">{$t(b.labelKey)}</span>
        </label>
        {#if b.id === 'account_actions'}
          <!-- The live region is always mounted, so the reason is announced
               when it appears rather than missed. -->
          <StatusMessage
            class="pl-6"
            message={accountsKnown === 'empty' ? $t('sidebar.accountRequired.body') : null}
            tone="info"
          />
        {/if}
      {/each}
    </fieldset>
  </SettingsField>
</section>
