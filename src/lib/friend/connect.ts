// Which mod to offer for connecting to a friend's world (spec §6). Facts about
// the three mods were checked in the game on 2027-01-01, not taken from their
// descriptions.

import type { InstalledMod } from '$lib/ipc/bindings';

export type ConnectId = 'mcwifipnp' | 'e4mc' | 'e4all';

export const CONNECT_MODS: Record<
  ConnectId,
  { projectId: string; bothInstall: boolean; withoutLicence: boolean; excludes: ConnectId | null }
> = {
  mcwifipnp: { projectId: 'RTWpcTBp', bothInstall: false, withoutLicence: true, excludes: null },
  e4mc: { projectId: 'qANg5Jrr', bothInstall: false, withoutLicence: false, excludes: 'e4all' },
  // Declares that it provides e4mc: the game does not start with both.
  e4all: { projectId: 'fB1gJLGX', bothInstall: true, withoutLicence: true, excludes: 'e4mc' },
};

/** What the user said about the friend's licence. */
export type Licence = 'unknown' | 'yes' | 'no';

/** What the site answered about a build for this instance. */
export type BuildAnswer =
  | { kind: 'loading' }
  | { kind: 'failed'; message: string }
  | {
      kind: 'answered';
      build: { version_id: string; version_number: string; beta: boolean } | null;
    };

export type ModState =
  | { kind: 'installed' }
  | { kind: 'disabled'; sha1: string }
  | { kind: 'blocked'; by: ConnectId }
  | { kind: 'loading' }
  | { kind: 'unknown'; message: string }
  | { kind: 'no-build' }
  | { kind: 'available'; versionId: string; version: string; beta: boolean };

export function offer(licence: Licence): { first: ConnectId; others: ConnectId[] } {
  const others: ConnectId[] = ['e4mc', 'e4all'];
  return {
    first: 'mcwifipnp',
    others: others.filter((id) => licence !== 'no' || CONNECT_MODS[id].withoutLicence),
  };
}

/** From Modrinth by its project; from another site, or added by hand, by its
 *  file, which the three name after themselves. */
function isMod(id: ConnectId, m: InstalledMod): boolean {
  return m.source === 'modrinth'
    ? m.project_id === CONNECT_MODS[id].projectId
    : m.filename.toLowerCase().startsWith(id);
}

export function stateOf(id: ConnectId, installed: InstalledMod[], answer: BuildAnswer): ModState {
  const row = (of: ConnectId) => installed.find((m) => isMod(of, m));
  const own = row(id);
  if (own?.enabled) return { kind: 'installed' };
  const rival = CONNECT_MODS[id].excludes;
  if (rival && row(rival)?.enabled) return { kind: 'blocked', by: rival };
  if (own) return { kind: 'disabled', sha1: own.sha1 };
  if (answer.kind === 'loading') return { kind: 'loading' };
  if (answer.kind === 'failed') return { kind: 'unknown', message: answer.message };
  if (!answer.build) return { kind: 'no-build' };
  const { version_id, version_number, beta } = answer.build;
  return { kind: 'available', versionId: version_id, version: version_number, beta };
}

/** A name every system accepts, with the instance's own letters kept: the friend
 *  sees it in a chat. */
export function friendFilename(instanceName: string, now: Date): string {
  const two = (n: number) => String(n).padStart(2, '0');
  const day = `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
  // biome-ignore lint/suspicious/noControlCharactersInRegex: Windows refuses them in a name
  const safe = instanceName.replace(/[<>:"/\\|?*\u0000-\u001f]/g, '_').trim() || 'Minecraft';
  return `${safe} ${day}.mrpack`;
}
