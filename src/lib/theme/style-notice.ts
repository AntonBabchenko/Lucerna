// Said once, by the release that changes the default look: there is a new one,
// themes can be added, and Classic is still in Settings. Silent while the
// default is Classic (styles.ts).
//
// "Once" and "only for someone who had the old look" both come from the list of
// changelog versions the user has not seen: a new install has none, a dev build
// is not in it, and it is empty again on the next start.
import { get } from 'svelte/store';
import type { ChangelogVersion } from '$lib/changelog/types';
import { t } from '$lib/i18n';
import { openSettingsAt } from '$lib/settings/state.svelte';
import { pushActionToast } from '$lib/toasts/toasts.svelte';
import type { StyleChoice } from './style.svelte';
import { CLASSIC, DEFAULT_STYLE, DEFAULT_STYLE_SINCE } from './styles';

export function announceNewStyle(
  since: readonly ChangelogVersion[],
  choice: StyleChoice,
  look: { style: string; since: string | null } = {
    style: DEFAULT_STYLE,
    since: DEFAULT_STYLE_SINCE,
  },
): void {
  if (look.style === CLASSIC || look.since === null) return;
  // Someone who chose a style still has it; nothing changed for them.
  if (choice !== null) return;
  if (!since.some((v) => v.version === look.since)) return;
  const tr = get(t);
  pushActionToast(
    'info',
    tr('page.newStyle.title'),
    { label: tr('page.newStyle.action'), run: () => void openSettingsAt('appearance.style') },
    [tr('page.newStyle.detail')],
  );
}
