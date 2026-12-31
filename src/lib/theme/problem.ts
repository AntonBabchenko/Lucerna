// Why a file is not a usable theme, in words. The backend says which rule was
// broken (themes/format.rs); this is the only place that turns it into a sentence.
import { get } from 'svelte/store';
import { t } from '$lib/i18n';
import type { TranslationKey } from '$lib/i18n/keys.generated';
import type { ThemeProblem } from '$lib/ipc/bindings';
import { withDetailTail } from '$lib/ipc/format-error';

const KEY: Record<ThemeProblem['reason'], TranslationKey> = {
  too_large: 'settings.general.appearance.style.problem.tooLarge',
  not_a_theme: 'settings.general.appearance.style.problem.notATheme',
  newer_format: 'settings.general.appearance.style.problem.newerFormat',
  bad_name: 'settings.general.appearance.style.problem.badName',
  bad_author: 'settings.general.appearance.style.problem.badAuthor',
  bad_color: 'settings.general.appearance.style.problem.badColor',
  bad_shape: 'settings.general.appearance.style.problem.badShape',
  empty: 'settings.general.appearance.style.problem.empty',
  unreadable: 'settings.general.appearance.style.problem.unreadable',
};

export function describeThemeProblem(p: ThemeProblem): string {
  const key = KEY[p.reason];
  if (p.reason === 'bad_color' || p.reason === 'bad_shape') {
    return get(t)(key, { name: p.name, value: p.value });
  }
  const text = get(t)(key);
  return p.reason === 'unreadable' ? withDetailTail(text, p.details) : text;
}
