// The one-time "Lucerna has a new look": each condition on its own, with the
// default overridden, because the shipped default is still Classic.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ChangelogVersion } from '$lib/changelog/types';
import { checkWhatsNew, whatsNewState } from '$lib/changelog/whats-new.svelte';
import { announceNewStyle } from '$lib/theme/style-notice';
import { dismiss, toastList } from '$lib/toasts/toasts.svelte';

const v = (version: string): ChangelogVersion => ({
  version,
  date: '2026-01-01',
  url: null,
  sections: [{ kind: 'added', heading: 'Added', items: ['x'] }],
});
const LOOK = { style: 'aurora', since: '0.30.0' };
const said = () => toastList().filter((t) => t.title === 'Lucerna has a new look').length;

beforeEach(() => {
  for (const t of [...toastList()]) dismiss(t.id);
  whatsNewState.entries = null;
});

describe('announceNewStyle', () => {
  it('speaks once to someone who had the old default', () => {
    announceNewStyle([v('0.30.0')], null, LOOK);
    expect(said()).toBe(1);
    expect(toastList()[0].action?.label).toBe('Open Appearance');
  });

  it.each([
    ['the default is still Classic', [v('0.30.0')], null, { style: 'classic', since: '0.30.0' }],
    ['the release is not named', [v('0.30.0')], null, { style: 'aurora', since: null }],
    ['a style was chosen', [v('0.30.0')], 'classic', LOOK],
    ['that release was seen before', [v('0.31.0')], null, LOOK],
    ['nothing is unseen', [], null, LOOK],
  ])('is silent when %s', (_why, since, choice, look) => {
    announceNewStyle(since, choice, look);
    expect(said()).toBe(0);
  });

  it('says nothing with what ships today', () => {
    announceNewStyle([v('0.30.0'), v('0.29.0')], null);
    expect(said()).toBe(0);
  });
});

describe('checkWhatsNew tells what is unseen', () => {
  const log = [v('0.30.0'), v('0.29.0')];
  const run = async (seen: string | null, current: string, mustWait = false) => {
    const onUnseen = vi.fn();
    await checkWhatsNew(seen, {
      entries: log,
      mustWait: async () => mustWait,
      currentVersion: async () => current,
      markSeen: async () => {},
      onUnseen,
    });
    return onUnseen.mock.calls.map(([since]) => since.map((x: ChangelogVersion) => x.version));
  };

  it('after an update, and only then', async () => {
    expect(await run('0.29.0', '0.30.0')).toEqual([['0.30.0']]);
    expect(await run('0.30.0', '0.30.0')).toEqual([]);
    expect(await run(null, '0.30.0')).toEqual([]);
    expect(await run('0.29.0', '0.31.0-dev')).toEqual([]);
    expect(await run('0.29.0', '0.30.0', true)).toEqual([]);
  });
});
