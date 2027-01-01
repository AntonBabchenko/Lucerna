import { beforeEach, describe, expect, it } from 'vitest';
import type { JavaNotice, KeptReason } from '$lib/ipc/bindings';
import { __resetJavaNoticesForTest, firstTimeSaid, javaNoticeToast } from '$lib/java/java-notice';

// What the user is told about the Java a game or a server started on
// (spec 2027-01-01 java-refresh §5.3).

const custom: JavaNotice = { kind: 'custom', path: '/opt/jdk/bin/java', version: '21.0.4' };
const kept = (
  reason: KeptReason,
  may_be_exposed = false,
  available: string | null = '21.0.13.1',
): JavaNotice => ({
  kind: 'kept',
  may_be_exposed,
  java: { component: 'java-runtime-delta', installed: '21.0.7', available, reason },
});
const cause = { kind: 'instance_busy' } as const;

describe('javaNoticeToast', () => {
  it('sends the user to the settings only for a Java they chose', () => {
    expect(javaNoticeToast(custom)).toMatchObject({
      titleKey: 'launch.java.customTitle',
      params: { version: '21.0.4', path: '/opt/jdk/bin/java' },
      lineKeys: ['launch.java.exposed', 'launch.java.customUpdate'],
      settings: true,
    });
    expect(javaNoticeToast(kept({ kind: 'in_use' })).settings).toBe(false);
  });

  it('says why the old Java stayed', () => {
    expect(javaNoticeToast(kept({ kind: 'in_use' }))).toMatchObject({
      titleKey: 'launch.java.keptTitle',
      params: { version: '21.0.7' },
      lineKeys: ['launch.java.keptInUse'],
      cause: null,
    });
    expect(javaNoticeToast(kept({ kind: 'update_failed', cause }))).toMatchObject({
      params: { available: '21.0.13.1' },
      lineKeys: ['launch.java.keptUpdateFailedTo'],
      cause,
    });
  });

  it('names no version when the newer one is not known', () => {
    const toast = javaNoticeToast(kept({ kind: 'update_failed', cause }, false, null));
    expect(toast.lineKeys).toEqual(['launch.java.keptUpdateFailed']);
  });

  it('mentions the vulnerability only when this computer may be open to it', () => {
    expect(javaNoticeToast(kept({ kind: 'check_failed', cause }, true)).lineKeys).toEqual([
      'launch.java.keptCheckFailed',
      'launch.java.exposed',
    ]);
    expect(javaNoticeToast(kept({ kind: 'in_use' })).lineKeys).not.toContain('launch.java.exposed');
  });
});

describe('firstTimeSaid', () => {
  beforeEach(() => __resetJavaNoticesForTest());

  it('is once per Java and reason', () => {
    expect(firstTimeSaid(custom)).toBe(true);
    expect(firstTimeSaid({ ...custom })).toBe(false);
    expect(firstTimeSaid({ ...custom, path: '/opt/other/bin/java' })).toBe(true);
    expect(firstTimeSaid(kept({ kind: 'in_use' }))).toBe(true);
    expect(firstTimeSaid(kept({ kind: 'in_use' }))).toBe(false);
    expect(firstTimeSaid(kept({ kind: 'update_failed', cause }))).toBe(true);
  });
});
