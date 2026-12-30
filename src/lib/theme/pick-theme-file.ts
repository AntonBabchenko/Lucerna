// The native file dialog for a theme file. The filter is a convenience; the
// backend refuses anything that is not a theme.
import { open as openFile } from '@tauri-apps/plugin-dialog';
import { get } from 'svelte/store';
import { t } from '$lib/i18n';

/** The picked path, or `null` when the dialog was cancelled. Throws when the
 *  dialog itself failed, so the caller can say so. */
export async function pickThemeFile(): Promise<string | null> {
  const picked = await openFile({
    multiple: false,
    directory: false,
    filters: [
      { name: get(t)('settings.general.appearance.style.fileFilter'), extensions: ['json'] },
    ],
  });
  return typeof picked === 'string' ? picked : null;
}
