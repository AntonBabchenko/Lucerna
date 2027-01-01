// A mod the server named when it refused the player: what the row says and
// which buttons it gets (spec 2027-01-01 server-mod-mismatch §4, §7). Pure, so
// "what we do not know is said so" is a table a test can read.

import type { TranslationKey } from '$lib/i18n/keys.generated';
import type {
  Diagnosis,
  ModSource,
  RefusedMod,
  ResolvedCandidate,
  ResolveTier,
  WantedMod,
} from '$lib/ipc/bindings';

/** One part of a row's text; the row joins them with «·». */
export type Said = { key: TranslationKey; values?: Record<string, string> };

export type RefusedAction =
  /** The catalogues are being asked. */
  | { kind: 'checking' }
  /** They could not be asked: not the same as "not there". */
  | { kind: 'retry' }
  | { kind: 'install'; candidate: ResolvedCandidate }
  /** Only similar projects: the user picks. */
  | { kind: 'choose'; candidates: ResolvedCandidate[] }
  | { kind: 'swap'; sha1: string; candidate: ResolvedCandidate }
  | { kind: 'pick_version'; sha1: string; source: ModSource; projectId: string }
  | { kind: 'enable'; sha1: string }
  | { kind: 'disable'; sha1: string }
  | { kind: 'search' };

const P = 'logs.repair.refusedMods.' as const;

export function rowKey(m: RefusedMod): string {
  return m.id ?? m.title ?? m.name;
}

/** What to ask the catalogues about this mod; null when no answer of theirs is needed. */
export function wantedOf(m: RefusedMod): WantedMod | null {
  if (m.fix.kind !== 'install' && m.fix.kind !== 'other_version') return null;
  return {
    id: m.id,
    title: m.title,
    version: m.server_version,
    project: m.fix.kind === 'other_version' ? m.fix.project : null,
  };
}

export function actionsOf(m: RefusedMod, tier: ResolveTier | undefined): RefusedAction[] {
  const fix = m.fix;
  switch (fix.kind) {
    case 'enable':
      return [{ kind: 'enable', sha1: fix.sha1 }];
    case 'disable':
      return [{ kind: 'disable', sha1: fix.sha1 }];
    case 'install':
      return [installAction(tier)];
    case 'other_version': {
      const change = versionAction(fix.sha1, tier);
      return fix.or_absent ? [change, { kind: 'disable', sha1: fix.sha1 }] : [change];
    }
  }
}

function installAction(tier: ResolveTier | undefined): RefusedAction {
  switch (tier?.tier) {
    case undefined:
      return { kind: 'checking' };
    case 'exact':
      return { kind: 'install', candidate: tier.candidate };
    case 'fuzzy':
      return { kind: 'choose', candidates: tier.candidates };
    case 'unresolved':
      return { kind: 'search' };
    case 'unreachable':
      return { kind: 'retry' };
  }
}

function versionAction(sha1: string, tier: ResolveTier | undefined): RefusedAction {
  switch (tier?.tier) {
    case undefined:
      return { kind: 'checking' };
    case 'exact': {
      const c = tier.candidate;
      // Any other version is a guess, and the newest may be the one already here.
      return c.is_server_version
        ? { kind: 'swap', sha1, candidate: c }
        : {
            kind: 'pick_version',
            sha1,
            source: c.target.source,
            projectId: c.target.project_id,
          };
    }
    // A mod that only looks like the installed one must not take its place.
    case 'fuzzy':
    case 'unresolved':
      return { kind: 'search' };
    case 'unreachable':
      return { kind: 'retry' };
  }
}

export function describe(m: RefusedMod, tier: ResolveTier | undefined): Said[] {
  const fix = m.fix.kind;
  const have = m.installed_version;
  const want = m.server_version;
  const out: Said[] = [];

  if (fix === 'other_version' && have && want) {
    out.push({ key: `${P}fromTo`, values: { have, want } });
  } else {
    if (fix === 'install') out.push({ key: `${P}haveNone` });
    else if (fix === 'enable') out.push({ key: `${P}haveOff` });
    else if (have) out.push({ key: `${P}have`, values: { version: have } });
    else out.push({ key: `${P}haveUnknown` });

    if (fix === 'disable') out.push({ key: `${P}serverNone` });
    else if (want) out.push({ key: `${P}server`, values: { version: want } });
    // The disabled mod is switched on whatever its version: nothing to add.
    else if (fix !== 'enable' && tier?.tier !== 'unresolved') out.push({ key: `${P}serverUnsaid` });
  }

  if (fix === 'install' || fix === 'other_version') {
    if (tier?.tier === 'unresolved') out.push({ key: `${P}notFound` });
    else if (tier?.tier === 'unreachable') out.push({ key: `${P}unreachable` });
    else if (tier?.tier === 'fuzzy')
      out.push({ key: fix === 'install' ? `${P}similar` : `${P}notFound` });
    else if (tier?.tier === 'exact' && want && !tier.candidate.is_server_version)
      out.push({ key: `${P}versionNotFound` });
  }
  return out;
}

/**
 * Whether searching for the mod that breaks the game may help with this log. A
 * refusal that names its mods leaves nothing to look for: the game is fine.
 */
export const searchMayHelp = (d: Pick<Diagnosis, 'pattern_id'> | null): boolean =>
  d?.pattern_id !== 'server-mod-mismatch';
