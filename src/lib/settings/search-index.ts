// The searchable-settings registry: the single source of truth for what the
// Settings search can find and where each hit lives. Declared as a
// Record<SettingsAnchor, …> so a missing or stray entry is a COMPILE error
// (mirrors the make-omission-a-compile-error pattern). The SETTINGS_SEARCH
// literal and SETTINGS_ENTRIES are added in a later step once the i18n keys
// exist.
import { stringAt } from '$lib/i18n/catalog';
import { BUNDLED_LOCALES } from '$lib/i18n/dictionaries';
import type { TranslationKey } from '$lib/i18n/keys.generated';
import type { SettingsTab } from './state.svelte';

/** Stable id for one searchable control. `<tab>.<control>`. */
export type SettingsAnchor =
  | 'appearance.theme'
  | 'appearance.style'
  | 'appearance.language'
  | 'appearance.rainbowIcons'
  | 'appearance.iconZoom'
  | 'appearance.sidebarButtons'
  | 'game.tray'
  | 'game.serverPing'
  | 'game.settingsSync'
  | 'game.gpu'
  | 'game.java'
  | 'integrations.curseforgeKey'
  | 'integrations.aiTranslation'
  | 'privacy.overview'
  | 'storage.cache'
  | 'storage.logRetention'
  | 'storage.modMetadataCache'
  | 'storage.dataLocation'
  | 'storage.openDataFolder'
  | 'updates.startupCheck'
  | 'updates.changelog'
  | 'help.tipsLevel'
  | 'help.replayTours'
  | 'help.support'
  | 'help.logFolder'
  | 'about.repo'
  | 'about.versionInfo'
  | 'about.privacyPolicy'
  | 'about.license';

export interface SettingsSearchEntry {
  anchor: SettingsAnchor;
  tab: SettingsTab;
  labelKey: TranslationKey;
  keywordsKey: TranslationKey;
  /**
   * The i18n keys the panel renders inside this anchor's SettingsField — its
   * heading, label, button — so the words printed on the page are searchable
   * without repeating them in the keywords, and so the search label can be
   * checked against them (every word of the label is a word the page shows).
   */
  visibleKeys: readonly TranslationKey[];
  /**
   * Words that are no key of the current locale but must still find the row,
   * matched as keywords. The language row's are every bundled language's name
   * for itself and its own word for "Language", so someone stuck in a UI they
   * cannot read finds it in their own language.
   */
  extraKeywords?: readonly string[];
}

const LANGUAGE_HEADING_KEY = 'settings.general.appearance.language' satisfies TranslationKey;

/** Every bundled language's endonym and its own word for the "Language" heading. */
export const LANGUAGE_SEARCH_WORDS: readonly string[] = BUNDLED_LOCALES.flatMap((l) => {
  const heading = stringAt(l.dict, LANGUAGE_HEADING_KEY.split('.'));
  return heading ? [l.endonym, heading] : [l.endonym];
});

/**
 * Anchors where moving keyboard focus on jump is safe: text fields the user
 * came to type into. A toggle, select or section never takes focus (on a
 * slider a focus grab turns the next arrow key into a silent edit). The
 * CurseForge key field is one — the banners say "add a key" — and its
 * `ApiKeyField` marks the input with `data-flash-focus`, which `fieldFlash`
 * prefers over the first focusable and waits for if it is still disabled.
 */
const FOCUSABLE_ANCHORS: readonly SettingsAnchor[] = ['integrations.curseforgeKey'];

export function shouldFocusAnchor(anchor: SettingsAnchor): boolean {
  return FOCUSABLE_ANCHORS.includes(anchor);
}

/** The registry. Record<SettingsAnchor, …> ⇒ every anchor MUST appear exactly
 *  once (compile error otherwise). Insertion order = display order (grouped by
 *  section). Each labelKey/keywordsKey follows `settings.search.{labels,keywords}.<anchor>`. */
export const SETTINGS_SEARCH: Record<SettingsAnchor, SettingsSearchEntry> = {
  'appearance.theme': {
    anchor: 'appearance.theme',
    tab: 'appearance',
    labelKey: 'settings.search.labels.appearance.theme',
    keywordsKey: 'settings.search.keywords.appearance.theme',
    visibleKeys: [
      'settings.general.appearance.theme',
      'settings.general.appearance.themeSystem',
      'settings.general.appearance.themeLight',
      'settings.general.appearance.themeDark',
    ],
  },
  'appearance.style': {
    anchor: 'appearance.style',
    tab: 'appearance',
    labelKey: 'settings.search.labels.appearance.style',
    keywordsKey: 'settings.search.keywords.appearance.style',
    visibleKeys: [
      'settings.general.appearance.style.title',
      'settings.general.appearance.style.import',
      'settings.general.appearance.style.guide',
    ],
  },
  'appearance.language': {
    anchor: 'appearance.language',
    tab: 'appearance',
    labelKey: 'settings.search.labels.appearance.language',
    keywordsKey: 'settings.search.keywords.appearance.language',
    visibleKeys: ['settings.general.appearance.language'],
    extraKeywords: LANGUAGE_SEARCH_WORDS,
  },
  'appearance.rainbowIcons': {
    anchor: 'appearance.rainbowIcons',
    tab: 'appearance',
    labelKey: 'settings.search.labels.appearance.rainbowIcons',
    keywordsKey: 'settings.search.keywords.appearance.rainbowIcons',
    visibleKeys: ['settings.general.appearance.rainbowIcons'],
  },
  'appearance.iconZoom': {
    anchor: 'appearance.iconZoom',
    tab: 'appearance',
    labelKey: 'settings.search.labels.appearance.iconZoom',
    keywordsKey: 'settings.search.keywords.appearance.iconZoom',
    visibleKeys: ['settings.general.appearance.iconZoom'],
  },
  'appearance.sidebarButtons': {
    anchor: 'appearance.sidebarButtons',
    tab: 'appearance',
    labelKey: 'settings.search.labels.appearance.sidebarButtons',
    keywordsKey: 'settings.search.keywords.appearance.sidebarButtons',
    visibleKeys: ['settings.general.appearance.sidebarButtons.title'],
  },
  'game.tray': {
    anchor: 'game.tray',
    tab: 'game',
    labelKey: 'settings.search.labels.game.tray',
    keywordsKey: 'settings.search.keywords.game.tray',
    visibleKeys: [
      'settings.general.playing.title',
      'settings.general.playing.startWindowLabel',
      'settings.general.playing.keep',
      'settings.general.playing.minimise',
      'settings.general.playing.hideToTray',
    ],
  },
  'game.serverPing': {
    anchor: 'game.serverPing',
    tab: 'game',
    labelKey: 'settings.search.labels.game.serverPing',
    keywordsKey: 'settings.search.keywords.game.serverPing',
    visibleKeys: ['settings.general.serverPing.title', 'settings.general.serverPing.label'],
  },
  'game.settingsSync': {
    anchor: 'game.settingsSync',
    tab: 'game',
    labelKey: 'settings.search.labels.game.settingsSync',
    keywordsKey: 'settings.search.keywords.game.settingsSync',
    visibleKeys: ['settings.general.settingsSync.title', 'settings.general.settingsSync.label'],
  },
  'game.gpu': {
    anchor: 'game.gpu',
    tab: 'game',
    labelKey: 'settings.search.labels.game.gpu',
    keywordsKey: 'settings.search.keywords.game.gpu',
    visibleKeys: ['settings.general.gpu.title', 'settings.general.gpu.label'],
  },
  'game.java': {
    anchor: 'game.java',
    tab: 'game',
    labelKey: 'settings.search.labels.game.java',
    keywordsKey: 'settings.search.keywords.game.java',
    visibleKeys: ['settings.general.java.title', 'settings.general.java.intro'],
  },
  'integrations.curseforgeKey': {
    anchor: 'integrations.curseforgeKey',
    tab: 'integrations',
    labelKey: 'settings.search.labels.integrations.curseforgeKey',
    keywordsKey: 'settings.search.keywords.integrations.curseforgeKey',
    visibleKeys: ['settings.curseforge.title', 'settings.curseforge.inputLabelNew'],
  },
  'integrations.aiTranslation': {
    anchor: 'integrations.aiTranslation',
    tab: 'integrations',
    labelKey: 'settings.search.labels.integrations.aiTranslation',
    keywordsKey: 'settings.search.keywords.integrations.aiTranslation',
    visibleKeys: ['settings.aiTranslation.title'],
  },
  'privacy.overview': {
    anchor: 'privacy.overview',
    tab: 'privacy',
    labelKey: 'settings.search.labels.privacy.overview',
    keywordsKey: 'settings.search.keywords.privacy.overview',
    visibleKeys: ['settings.sections.privacy', 'settings.privacy.title'],
  },
  'storage.dataLocation': {
    anchor: 'storage.dataLocation',
    tab: 'storage',
    labelKey: 'settings.search.labels.storage.dataLocation',
    keywordsKey: 'settings.search.keywords.storage.dataLocation',
    visibleKeys: ['settings.storage.dataLocation.heading'],
  },
  // Right after its block: a tie on the query breaks by registry order.
  'storage.openDataFolder': {
    anchor: 'storage.openDataFolder',
    tab: 'storage',
    labelKey: 'settings.search.labels.storage.openDataFolder',
    keywordsKey: 'settings.search.keywords.storage.openDataFolder',
    visibleKeys: ['settings.storage.dataLocation.openDataFolderBtn'],
  },
  'storage.cache': {
    anchor: 'storage.cache',
    tab: 'storage',
    labelKey: 'settings.search.labels.storage.cache',
    keywordsKey: 'settings.search.keywords.storage.cache',
    visibleKeys: ['settings.storage.cacheTitle', 'settings.storage.clearBtn'],
  },
  'storage.modMetadataCache': {
    anchor: 'storage.modMetadataCache',
    tab: 'storage',
    labelKey: 'settings.search.labels.storage.modMetadataCache',
    keywordsKey: 'settings.search.keywords.storage.modMetadataCache',
    visibleKeys: [
      'settings.general.modMetadataCache.title',
      'settings.general.modMetadataCache.ttlLabel',
    ],
  },
  'storage.logRetention': {
    anchor: 'storage.logRetention',
    tab: 'storage',
    labelKey: 'settings.search.labels.storage.logRetention',
    keywordsKey: 'settings.search.keywords.storage.logRetention',
    visibleKeys: [
      'settings.general.logRetention.title',
      'settings.general.logRetention.enableLabel',
    ],
  },
  'updates.startupCheck': {
    anchor: 'updates.startupCheck',
    tab: 'updates',
    labelKey: 'settings.search.labels.updates.startupCheck',
    keywordsKey: 'settings.search.keywords.updates.startupCheck',
    visibleKeys: ['settings.general.updates.startupLabel'],
  },
  'updates.changelog': {
    anchor: 'updates.changelog',
    tab: 'updates',
    labelKey: 'settings.search.labels.updates.changelog',
    keywordsKey: 'settings.search.keywords.updates.changelog',
    visibleKeys: ['settings.changelog.title'],
  },
  'help.tipsLevel': {
    anchor: 'help.tipsLevel',
    tab: 'help',
    labelKey: 'settings.search.labels.help.tipsLevel',
    keywordsKey: 'settings.search.keywords.help.tipsLevel',
    visibleKeys: ['settings.general.tips.title', 'settings.general.tips.levelLabel'],
  },
  'help.replayTours': {
    anchor: 'help.replayTours',
    tab: 'help',
    labelKey: 'settings.search.labels.help.replayTours',
    keywordsKey: 'settings.search.keywords.help.replayTours',
    visibleKeys: ['settings.general.onboarding.title', 'settings.general.onboarding.replayBtn'],
  },
  // The support block's bug link. The log button has its own entry below; the
  // security line sits outside this field and is reached by keyword.
  'help.support': {
    anchor: 'help.support',
    tab: 'help',
    labelKey: 'settings.search.labels.help.support',
    keywordsKey: 'settings.search.keywords.help.support',
    visibleKeys: ['settings.help.support.title', 'settings.help.support.reportBug'],
  },
  'help.logFolder': {
    anchor: 'help.logFolder',
    tab: 'help',
    labelKey: 'settings.search.labels.help.logFolder',
    keywordsKey: 'settings.search.keywords.help.logFolder',
    visibleKeys: ['settings.help.support.openLogFolder'],
  },
  'about.repo': {
    anchor: 'about.repo',
    tab: 'about',
    labelKey: 'settings.search.labels.about.repo',
    keywordsKey: 'settings.search.keywords.about.repo',
    visibleKeys: ['settings.about.viewOnGitHub'],
  },
  'about.versionInfo': {
    anchor: 'about.versionInfo',
    tab: 'about',
    labelKey: 'settings.search.labels.about.versionInfo',
    keywordsKey: 'settings.search.keywords.about.versionInfo',
    visibleKeys: ['settings.about.copyVersionInfo'],
  },
  'about.privacyPolicy': {
    anchor: 'about.privacyPolicy',
    tab: 'about',
    labelKey: 'settings.search.labels.about.privacyPolicy',
    keywordsKey: 'settings.search.keywords.about.privacyPolicy',
    visibleKeys: ['settings.about.privacyPolicy'],
  },
  'about.license': {
    anchor: 'about.license',
    tab: 'about',
    labelKey: 'settings.search.labels.about.license',
    keywordsKey: 'settings.search.keywords.about.license',
    visibleKeys: ['settings.about.readLicense'],
  },
};

/** Registry values in display order. Consumed by the search field. */
export const SETTINGS_ENTRIES: SettingsSearchEntry[] = Object.values(SETTINGS_SEARCH);
