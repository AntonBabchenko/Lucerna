import { describe, expect, it } from 'vitest';
import {
  launchOf,
  lineFor,
  progressOf,
  questionView,
  resultView,
  screenFor,
} from '../src/lib/bisect/bisect-view';
import en from '../src/lib/i18n/locales/en.json';
import type {
  BisectMod,
  BisectPhase,
  BisectState,
  BisectView,
  CulpritView,
  EndView,
  LaunchView,
  PartnerView,
} from '../src/lib/ipc/bindings';

const launch: LaunchView = { number: 3, step: 'halve', left: 4, on: 12, suspicion: 12 };
const PHASES: Record<BisectPhase['kind'], BisectPhase> = {
  ready: { kind: 'ready', launch, interrupted: false },
  preparing: { kind: 'preparing', launch },
  running: { kind: 'running', launch },
  question: { kind: 'question', launch, question: 'closed', crash: null },
  end: { kind: 'end', end: { kind: 'not_mods' } },
  instance_changed: { kind: 'instance_changed' },
};
const state = (phase: BisectPhase): BisectState => ({
  kind: 'search',
  search: {
    symptom: 'crash',
    world: null,
    mods: 48,
    always_on: 0,
    skipped: 0,
    answers: [],
    can_undo: false,
    phase,
  } satisfies BisectView,
});

const mod = (name: string): BisectMod => ({
  sha1: `sha-${name}`,
  filename: `${name}.jar`,
  name,
  version: '1.0',
});
const culprit = (names: string[], partner: PartnerView = { kind: 'not_asked' }): CulpritView => ({
  mods: names.map(mod),
  group: names.length > 1,
  partner,
});
const found = (
  culprits: CulpritView[],
  over: Partial<Extract<EndView, { kind: 'found' }>> = {},
): EndView => ({
  kind: 'found',
  culprits,
  cure: 'confirmed',
  shared_partner: null,
  partner_launches: null,
  ...over,
});
const keys = (end: EndView, alwaysOn = 0) => resultView(end, alwaysOn).lines.map((l) => l.key);
const rows = (end: EndView) =>
  resultView(end, 0).rows.map((r) => [r.mods.map((m) => m.name).join('+'), r.canTurnOff]);

describe('the screen of a mod search', () => {
  it('follows the state of the search', () => {
    expect(screenFor(null, false)).toBe('loading');
    expect(screenFor({ kind: 'none' }, false)).toBe('start');
    expect(screenFor({ kind: 'unreadable' }, false)).toBe('unreadable');
    expect(Object.values(PHASES).map((p) => [p.kind, screenFor(state(p), false)])).toEqual([
      ['ready', 'ready'],
      ['preparing', 'preparing'],
      ['running', 'running'],
      ['question', 'question'],
      ['end', 'result'],
      ['instance_changed', 'changed'],
    ]);
  });

  it('shows a copy that this window started before the backend state is read again', () => {
    expect(screenFor({ kind: 'none' }, true)).toBe('preparing');
    expect(screenFor(state(PHASES.ready), true)).toBe('preparing');
  });

  it('counts answered launches, never more than it expects', () => {
    expect(progressOf(launch)).toEqual({ total: 6, percent: 33 });
    expect(progressOf({ ...launch, number: 1, left: 7 })).toEqual({ total: 7, percent: 0 });
    expect(progressOf({ ...launch, number: 9, left: 0 })).toEqual({ total: 9, percent: 89 });
    expect(launchOf(PHASES.end)).toBeNull();
  });

  it('has a line on the Overview only while there is a search', () => {
    expect(lineFor(null)).toBeNull();
    expect(lineFor({ kind: 'none' })).toBeNull();
    expect(lineFor({ kind: 'unreadable' })).toBe('bisect.line.unfinished');
    expect(lineFor(state(PHASES.running))).toBe('bisect.line.running');
    expect(lineFor(state(PHASES.question))).toBe('bisect.line.question');
    expect(lineFor(state(PHASES.end))).toBe('bisect.line.result');
  });
});

describe('the question after a launch', () => {
  const said = (q: ReturnType<typeof questionView>) =>
    q.options.map((o) => (o.primary ? `${o.said}*` : o.said));

  it('suggests no answer when the game was simply closed', () => {
    for (const symptom of ['crash', 'misbehaves'] as const) {
      expect(said(questionView('closed', symptom, 'halve'))).toEqual(['problem', 'no_problem']);
    }
  });

  it('suggests not counting a crash that is not known to be the one', () => {
    for (const q of ['different_crash', 'unknown_crash', 'crash_instead'] as const) {
      expect(said(questionView(q, 'crash', 'halve'))).toEqual([
        'dont_count*',
        'problem',
        'no_problem',
      ]);
    }
    expect(said(questionView('same_crash', 'crash', 'halve'))).toEqual([
      'problem*',
      'dont_count',
      'no_problem',
    ]);
  });

  it('has no «do not count» for the very first launch', () => {
    for (const q of [
      'closed',
      'same_crash',
      'different_crash',
      'unknown_crash',
      'crash_instead',
    ] as const) {
      const options = questionView(q, 'crash', 'all').options.map((o) => o.said);
      expect([...options].sort()).toEqual(['no_problem', 'problem']);
    }
    expect(questionView('different_crash', 'crash', 'all').text).toBe(
      'bisect.question.differentFirst',
    );
  });
});

describe('the result', () => {
  // A text with a value nobody passes shows its raw placeholder.
  it('passes every value its texts use', () => {
    const withB = (enough: boolean | null): PartnerView => ({
      kind: 'with',
      mods: [{ mods: [mod('B')], group: false, enough }],
    });
    const ends: EndView[] = [
      found([culprit(['A'])]),
      found([culprit(['A', 'B'])]),
      found([culprit(['A'])], { cure: 'unchecked' }),
      found([culprit(['A'])], { cure: 'still_there' }),
      found([culprit(['A'], { kind: 'alone' })]),
      ...[true, false, null].map((e) => found([culprit(['A'], withB(e))])),
      found([culprit(['A'], withB(null)), culprit(['C'], withB(null))]),
      found([culprit(['A'], withB(null)), culprit(['C'], withB(null))], {
        shared_partner: [mod('B')],
      }),
      { kind: 'not_mods' },
      { kind: 'not_reproduced' },
      { kind: 'could_not_tell' },
    ];
    for (const end of ends) {
      for (const line of resultView(end, 2).lines) {
        const text = line.key.split('.').reduce<unknown>((o, k) => (o as never)[k], en) as string;
        for (const [, name] of text.matchAll(/\{(\w+)[,}]/g)) {
          expect(Object.keys(line.values ?? {}), line.key).toContain(name);
        }
      }
    }
  });

  it('names no mod when there is none to name', () => {
    for (const kind of ['not_reproduced', 'not_mods', 'could_not_tell'] as const) {
      expect(resultView({ kind }, 0).rows).toEqual([]);
    }
    expect(keys({ kind: 'not_mods' })).toContain('bisect.result.notMods');
    expect(keys({ kind: 'not_mods' }, 2)).toEqual([
      'bisect.result.notModsButAlwaysOn',
      'bisect.result.notModsNext',
    ]);
  });

  it('says how sure it is', () => {
    expect(keys(found([culprit(['A'])]))).toEqual(['bisect.result.one']);
    expect(keys(found([culprit(['A'])], { cure: 'unchecked' }))).toEqual([
      'bisect.result.unchecked',
    ]);
    expect(keys(found([culprit(['A'])], { cure: 'still_there' }))).toEqual([
      'bisect.result.stillThere',
    ]);
    expect(resultView(found([culprit(['A'])], { cure: 'unchecked' }), 0).title).toBe(
      'bisect.result.likelyTitle',
    );
  });

  it('calls a group a group', () => {
    const end = found([culprit(['A', 'B', 'C'])]);
    expect(resultView(end, 0).lines).toEqual([
      { key: 'bisect.result.group', values: { count: 3 } },
    ]);
    expect(rows(end)).toEqual([['A+B+C', true]]);
  });

  it('offers the other half of a conflict only where turning it off was checked', () => {
    const pair = (enough: boolean | null) =>
      found([
        culprit(['A'], {
          kind: 'with',
          mods: [{ mods: [mod('B')], group: false, enough }],
        }),
      ]);
    expect(keys(pair(true))).toEqual(['bisect.result.pair', 'bisect.result.eitherOff']);
    expect(rows(pair(true))).toEqual([
      ['A', true],
      ['B', true],
    ]);
    // It breaks the game with something else too: «only together» would be false.
    expect(keys(pair(false))).toEqual([
      'bisect.result.together',
      'bisect.result.thisOff',
      'bisect.result.otherNotEnough',
    ]);
    expect(rows(pair(false))).toEqual([
      ['A', true],
      ['B', false],
    ]);
    expect(keys(pair(null))).toEqual(['bisect.result.together', 'bisect.result.thisOff']);
    expect(rows(pair(null))[1]).toEqual(['B', false]);
  });

  it('says when a mod breaks the game alone, and when that is not known', () => {
    expect(keys(found([culprit(['A'], { kind: 'alone' })]))).toEqual([
      'bisect.result.one',
      'bisect.result.alone',
    ]);
    expect(keys(found([culprit(['A'], { kind: 'unknown' })]))).toEqual([
      'bisect.result.one',
      'bisect.result.partnerUnknown',
    ]);
  });

  it('leads with the mod that several causes conflict with', () => {
    const withB: PartnerView = {
      kind: 'with',
      mods: [{ mods: [mod('B')], group: false, enough: null }],
    };
    const end = found([culprit(['A'], withB), culprit(['C'], withB)], {
      shared_partner: [mod('B')],
    });
    expect(keys(end)).toEqual(['bisect.result.several', 'bisect.result.shared']);
    expect(resultView(end, 0).lines[0]?.values).toEqual({ mods: 'A, C' });
    expect(rows(end)).toEqual([
      ['B', true],
      ['A', true],
      ['C', true],
    ]);
    expect(resultView(end, 0).rows.filter((r) => r.primary)).toHaveLength(1);
    // Without the check, B is named in each pair and never offered; its row is there once.
    const unchecked = found([culprit(['A'], withB), culprit(['C'], withB)]);
    expect(rows(unchecked)).toEqual([
      ['A', true],
      ['C', true],
      ['B', false],
    ]);
  });
});
