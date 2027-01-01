// What the mod search's window shows (spec 2027-01-01-mod-bisect §6.2, §4.3, §9): which screen,
// which question, which words for a result. Plain functions; the store and the dialog hold no rules
// of their own.
import type { TranslationKey } from '$lib/i18n/keys.generated';
import type {
  BisectMod,
  BisectPhase,
  BisectState,
  CulpritView,
  EndView,
  LaunchView,
  Question,
  Said,
  StepKind,
  Symptom,
} from '$lib/ipc/bindings';

export type Screen =
  | 'loading'
  | 'start'
  | 'unreadable'
  | 'changed'
  | 'preparing'
  | 'ready'
  | 'running'
  | 'question'
  | 'result';

const PHASE_SCREEN: Record<BisectPhase['kind'], Screen> = {
  ready: 'ready',
  preparing: 'preparing',
  running: 'running',
  question: 'question',
  end: 'result',
  instance_changed: 'changed',
};

/** `copying`: this window is starting a search or a launch, which the last state read does not know
 *  yet. */
export function screenFor(state: BisectState | null, copying: boolean): Screen {
  if (copying) return 'preparing';
  if (state === null) return 'loading';
  if (state.kind === 'none') return 'start';
  if (state.kind === 'unreadable') return 'unreadable';
  return PHASE_SCREEN[state.search.phase.kind];
}

/** The launch a phase is about; null for an end. */
export function launchOf(phase: BisectPhase): LaunchView | null {
  return phase.kind === 'end' || phase.kind === 'instance_changed' ? null : phase.launch;
}

/** «Test launch 3 of about 7», and the bar: what is answered out of what is expected. */
export function progressOf(launch: LaunchView): { total: number; percent: number } {
  const done = launch.number - 1;
  const total = Math.max(launch.number, done + launch.left);
  return { total, percent: Math.round((done / total) * 100) };
}

export const STEP_TEXT: Record<StepKind, TranslationKey> = {
  all: 'bisect.step.all',
  none: 'bisect.step.none',
  halve: 'bisect.step.halve',
  cure: 'bisect.step.cure',
  needed: 'bisect.step.needed',
  recheck: 'bisect.step.recheck',
  partner: 'bisect.step.partner',
};

export type QuestionOption = { said: Said; label: TranslationKey; primary: boolean };
export type QuestionView = { text: TranslationKey; options: QuestionOption[] };

const option = (said: Said, label: TranslationKey, primary = false): QuestionOption => ({
  said,
  label,
  primary,
});

/**
 * The question after a launch. A closed game has two equal answers and none is suggested. A crash
 * that is not known to be the one looked for suggests «Don't count»: not counting costs one launch,
 * counting wrongly names an innocent mod.
 *
 * The very first launch only asks whether there is something to look for, so «Don't count» has no
 * meaning there.
 */
export function questionView(question: Question, symptom: Symptom, step: StepKind): QuestionView {
  const first = step === 'all';
  switch (question) {
    case 'closed':
      return {
        text:
          symptom === 'crash' ? 'bisect.question.closedCrash' : 'bisect.question.closedMisbehaves',
        options: [
          option('problem', 'bisect.question.yes'),
          option('no_problem', 'bisect.question.no'),
        ],
      };
    case 'same_crash':
      return {
        text: 'bisect.question.sameCrash',
        options: withoutSkipAtFirst(first, [
          option('problem', 'bisect.question.sameProblem', true),
          option('dont_count', 'bisect.question.dontCount'),
          option('no_problem', 'bisect.question.noProblem'),
        ]),
      };
    case 'different_crash':
      if (first) {
        return {
          text: 'bisect.question.differentFirst',
          options: [
            option('problem', 'bisect.question.searchThis'),
            option('no_problem', 'bisect.question.no'),
          ],
        };
      }
      return { text: 'bisect.question.differentCrash', options: crashOptions(first) };
    case 'unknown_crash':
      return { text: 'bisect.question.unknownCrash', options: crashOptions(first) };
    case 'crash_instead':
      return { text: 'bisect.question.crashInstead', options: crashOptions(first) };
    default: {
      const _exhaustive: never = question;
      return _exhaustive;
    }
  }
}

function crashOptions(first: boolean): QuestionOption[] {
  return withoutSkipAtFirst(first, [
    option('dont_count', 'bisect.question.dontCount', true),
    option('problem', 'bisect.question.sameProblem'),
    option('no_problem', 'bisect.question.noProblem'),
  ]);
}

function withoutSkipAtFirst(first: boolean, options: QuestionOption[]): QuestionOption[] {
  return first ? options.filter((o) => o.said !== 'dont_count') : options;
}

export type Line = { key: TranslationKey; values?: Record<string, string | number> };

/** One row of the result: a mod, or mods that could not be told apart. */
export type ResultRow = {
  mods: BisectMod[];
  group: boolean;
  role: 'cause' | 'partner';
  /** Turning it off is known to help, or not known to be useless. */
  canTurnOff: boolean;
  primary: boolean;
};

export type ResultView = { title: TranslationKey; lines: Line[]; rows: ResultRow[] };

export const namesOf = (mods: readonly BisectMod[]): string => mods.map((m) => m.name).join(', ');

/** The words and the mods of an end (spec §4.3). A doubt is said, never smoothed over. */
export function resultView(end: EndView, alwaysOn: number): ResultView {
  switch (end.kind) {
    case 'not_reproduced':
      return {
        title: 'bisect.result.notReproducedTitle',
        lines: [{ key: 'bisect.result.notReproduced' }],
        rows: [],
      };
    case 'not_mods':
      return {
        title: 'bisect.result.notModsTitle',
        lines: [
          alwaysOn > 0
            ? { key: 'bisect.result.notModsButAlwaysOn', values: { count: alwaysOn } }
            : { key: 'bisect.result.notMods' },
          { key: 'bisect.result.notModsNext' },
        ],
        rows: [],
      };
    case 'could_not_tell':
      return {
        title: 'bisect.result.couldNotTellTitle',
        lines: [{ key: 'bisect.result.couldNotTell' }],
        rows: [],
      };
    case 'found':
      return foundView(end);
    default: {
      const _exhaustive: never = end;
      return _exhaustive;
    }
  }
}

type Found = Extract<EndView, { kind: 'found' }>;

function foundView(end: Found): ResultView {
  const { culprits, cure, shared_partner: shared } = end;
  const rows: ResultRow[] = culprits.map((c) => ({
    mods: c.mods,
    group: c.group,
    role: 'cause',
    canTurnOff: true,
    primary: !shared,
  }));
  const all = culprits.flatMap((c) => c.mods);
  const mod = namesOf(all);
  const many = culprits.length > 1;
  const only = culprits[0];
  if (cure === 'still_there') {
    return {
      title: 'bisect.result.stillThereTitle',
      lines: [{ key: 'bisect.result.stillThere', values: { mod, count: all.length } }],
      rows,
    };
  }
  const lines: Line[] = [];
  if (cure === 'unchecked') {
    lines.push({ key: 'bisect.result.unchecked', values: { mod } });
  } else if (many) {
    // By name: the rows below can hold the other side of a conflict too.
    lines.push({
      key: 'bisect.result.several',
      values: { mods: mod },
    });
  } else if (only && !only.group) {
    lines.push(...oneCause(only, mod));
  }
  if (culprits.some((c) => c.group)) {
    lines.push({ key: 'bisect.result.group', values: { count: groupSize(culprits) } });
  }
  if (only && !many && only.group) lines.push(...partnerLines(only, mod));
  if (shared) {
    lines.push({ key: 'bisect.result.shared', values: { mod: namesOf(shared) } });
    rows.unshift({ mods: shared, group: false, role: 'partner', canTurnOff: true, primary: true });
  } else {
    for (const c of culprits) {
      if (c.partner.kind !== 'with') continue;
      if (many) {
        lines.push({
          key: 'bisect.result.pairOfSeveral',
          values: { mod: namesOf(c.mods), other: otherNames(c) },
        });
      }
      for (const p of c.partner.mods) {
        rows.push({
          mods: p.mods,
          group: p.group,
          role: 'partner',
          // With several causes each pair stays broken by the others, so only what was checked is
          // offered.
          canTurnOff: !p.group && p.enough === true,
          primary: false,
        });
      }
    }
  }
  return {
    title:
      cure === 'unchecked'
        ? 'bisect.result.likelyTitle'
        : !many && !only?.group
          ? 'bisect.result.foundTitle'
          : 'bisect.result.foundManyTitle',
    lines,
    rows: unique(rows),
  };
}

function oneCause(c: CulpritView, mod: string): Line[] {
  if (c.partner.kind !== 'with') {
    return [{ key: 'bisect.result.one', values: { mod } }, ...partnerLines(c, mod)];
  }
  return partnerLines(c, mod);
}

/** What the partner step found for the only cause. */
function partnerLines(c: CulpritView, mod: string): Line[] {
  const p = c.partner;
  switch (p.kind) {
    case 'not_asked':
      return [];
    case 'alone':
      return [{ key: 'bisect.result.alone', values: { mod } }];
    case 'unknown':
      return [{ key: 'bisect.result.partnerUnknown' }];
    case 'with': {
      // «Only together» is known when the game works without any one of them. Otherwise `mod` may
      // break it with something else too.
      const only = p.mods.every((m) => !m.group && m.enough === true);
      const lines: Line[] = [
        {
          key: only ? 'bisect.result.pair' : 'bisect.result.together',
          values: { mod, other: otherNames(c) },
        },
      ];
      const enough = p.mods.filter((m) => !m.group && m.enough === true).flatMap((m) => m.mods);
      const useless = p.mods.filter((m) => m.enough === false).flatMap((m) => m.mods);
      lines.push(
        enough.length > 0
          ? {
              key: 'bisect.result.eitherOff',
              values: { mod, other: namesOf(enough), count: enough.length },
            }
          : { key: 'bisect.result.thisOff', values: { mod } },
      );
      if (useless.length > 0) {
        lines.push({
          key: 'bisect.result.otherNotEnough',
          values: { mod, other: namesOf(useless) },
        });
      }
      return lines;
    }
    default: {
      const _exhaustive: never = p;
      return _exhaustive;
    }
  }
}

function otherNames(c: CulpritView): string {
  return c.partner.kind === 'with' ? namesOf(c.partner.mods.flatMap((p) => p.mods)) : '';
}

const groupSize = (culprits: readonly CulpritView[]): number =>
  culprits.filter((c) => c.group).reduce((n, c) => n + c.mods.length, 0);

/** Two causes can share a partner: one row for it. */
function unique(rows: ResultRow[]): ResultRow[] {
  const seen = new Map<string, ResultRow>();
  for (const r of rows) {
    const key = r.mods.map((m) => m.sha1).join(' ');
    if (!seen.has(key)) seen.set(key, r);
  }
  return [...seen.values()];
}

/** The Overview's line while a search is not ended; null = no search. */
export function lineFor(state: BisectState | null): TranslationKey | null {
  if (state === null || state.kind === 'none') return null;
  if (state.kind === 'unreadable') return 'bisect.line.unfinished';
  switch (state.search.phase.kind) {
    case 'running':
    case 'preparing':
      return 'bisect.line.running';
    case 'question':
      return 'bisect.line.question';
    case 'end':
      return 'bisect.line.result';
    default:
      return 'bisect.line.unfinished';
  }
}

/** The same steps in the list of what is already checked. */
export const ANSWER_STEP: Record<StepKind, TranslationKey> = {
  all: 'bisect.answers.step.all',
  none: 'bisect.answers.step.none',
  halve: 'bisect.answers.step.some',
  cure: 'bisect.answers.step.without',
  needed: 'bisect.answers.step.some',
  recheck: 'bisect.answers.step.again',
  partner: 'bisect.answers.step.some',
};
