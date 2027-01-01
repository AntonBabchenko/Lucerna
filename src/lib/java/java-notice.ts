// The warning about the Java a game or an own server started on: a Java the
// user chose that may be vulnerable, or Lucerna's own that stayed old. Said
// after the start, once per launcher session for the same Java and reason.
import type { TranslationKey } from '$lib/i18n/keys.generated';
import type { Error as IpcError, JavaNotice } from '$lib/ipc/bindings';

export type JavaNoticeToast = {
  titleKey: TranslationKey;
  /** For the title's and the lines' placeholders. */
  params: { version: string; available: string; path: string };
  lineKeys: TranslationKey[];
  /** The reason as `formatError` words it, shown after the lines. */
  cause: IpcError | null;
  /** Offer «Java settings»: the user chose this Java, so only they can change it. */
  settings: boolean;
};

/** Pure: the page translates, formats the cause and wires the button. */
export function javaNoticeToast(notice: JavaNotice): JavaNoticeToast {
  if (notice.kind === 'custom') {
    return {
      titleKey: 'launch.java.customTitle',
      params: { version: notice.version, available: '', path: notice.path },
      lineKeys: ['launch.java.exposed', 'launch.java.customUpdate'],
      cause: null,
      settings: true,
    };
  }
  const { installed, available, reason } = notice.java;
  const lineKeys: TranslationKey[] = [];
  let cause: IpcError | null = null;
  switch (reason.kind) {
    case 'in_use':
      lineKeys.push('launch.java.keptInUse');
      break;
    case 'check_failed':
      lineKeys.push('launch.java.keptCheckFailed');
      cause = reason.cause;
      break;
    case 'update_failed':
      lineKeys.push(
        available === null ? 'launch.java.keptUpdateFailed' : 'launch.java.keptUpdateFailedTo',
      );
      cause = reason.cause;
      break;
  }
  if (notice.may_be_exposed) lineKeys.push('launch.java.exposed');
  return {
    titleKey: 'launch.java.keptTitle',
    params: { version: installed, available: available ?? '', path: '' },
    lineKeys,
    cause,
    settings: false,
  };
}

const said = new Set<string>();

/** Whether `notice` is new this session. Asking marks it as said. */
export function firstTimeSaid(notice: JavaNotice): boolean {
  const key =
    notice.kind === 'custom'
      ? `custom:${notice.path}:${notice.version}`
      : `kept:${notice.java.component}:${notice.java.installed}:${notice.java.reason.kind}`;
  if (said.has(key)) return false;
  said.add(key);
  return true;
}

export function __resetJavaNoticesForTest(): void {
  said.clear();
}
