import { expect, it, describe as suite } from 'vitest';
import type { ModFix, RefusedMod, ResolvedCandidate, ResolveTier } from '$lib/ipc/bindings';
import { actionsOf, describe, searchMayHelp, wantedOf } from '$lib/logs/refused-view';

const mod = (fix: ModFix, over: Partial<RefusedMod> = {}): RefusedMod => ({
  id: 'lootr',
  title: null,
  name: 'Lootr',
  installed_version: null,
  server_version: null,
  fix,
  ...over,
});
const other = (over: Partial<Extract<ModFix, { kind: 'other_version' }>> = {}): ModFix => ({
  kind: 'other_version',
  sha1: 'aa',
  project: { source: 'modrinth', project_id: 'P' },
  or_absent: false,
  needed_by: [],
  ...over,
});
const candidate = (isServer: boolean): ResolvedCandidate =>
  ({
    target: { source: 'modrinth', project_id: 'P', version_id: 'V' },
    display: { name: 'Lootr' },
    version_label: '1.2',
    is_server_version: isServer,
  }) as unknown as ResolvedCandidate;
const exact = (isServer: boolean): ResolveTier => ({
  tier: 'exact',
  candidate: candidate(isServer),
});
const kinds = (m: RefusedMod, t?: ResolveTier) => actionsOf(m, t).map((a) => a.kind);
const said = (m: RefusedMod, t?: ResolveTier) =>
  describe(m, t).map((s) => s.key.replace('logs.repair.refusedMods.', ''));

suite('what a refused mod offers', () => {
  it('asks the catalogues only about a mod to install or to change', () => {
    expect(wantedOf(mod({ kind: 'enable', sha1: 'aa' }))).toBeNull();
    expect(wantedOf(mod({ kind: 'disable', sha1: 'aa', needed_by: [] }))).toBeNull();
    expect(wantedOf(mod({ kind: 'install' }, { server_version: '1.2' }))).toEqual({
      id: 'lootr',
      title: null,
      version: '1.2',
      project: null,
    });
    expect(wantedOf(mod(other()))?.project).toEqual({ source: 'modrinth', project_id: 'P' });
  });

  it('waits for the answer, and tells "not there" from "could not ask"', () => {
    const m = mod({ kind: 'install' });
    expect(kinds(m)).toEqual(['checking']);
    expect(kinds(m, { tier: 'unresolved' })).toEqual(['search']);
    expect(kinds(m, { tier: 'unreachable' })).toEqual(['retry']);
    expect(said(m, { tier: 'unresolved' })).toEqual(['haveNone', 'notFound']);
    expect(said(m, { tier: 'unreachable' })).toEqual(['haveNone', 'serverUnsaid', 'unreachable']);
  });

  it('lets the user pick among similar mods, but never puts one in the place of an installed mod', () => {
    const fuzzy: ResolveTier = { tier: 'fuzzy', candidates: [candidate(false)] };
    expect(kinds(mod({ kind: 'install' }), fuzzy)).toEqual(['choose']);
    expect(kinds(mod(other()), fuzzy)).toEqual(['search']);
  });

  it("switches to the server's version only when the catalogue has exactly it", () => {
    const m = mod(other(), { installed_version: '1.1', server_version: '1.2' });
    expect(kinds(m, exact(true))).toEqual(['swap']);
    expect(kinds(m, exact(false))).toEqual(['pick_version']);
    expect(said(m, exact(true))).toEqual(['fromTo']);
    expect(said(m, exact(false))).toEqual(['fromTo', 'versionNotFound']);
  });

  it('offers both answers when the game did not say whether the server has the mod', () => {
    const m = mod(other({ or_absent: true }), { installed_version: '1.1' });
    expect(kinds(m, exact(false))).toEqual(['pick_version', 'disable']);
    expect(said(m, exact(false))).toEqual(['have', 'serverUnsaid']);
  });

  it('says it when a missing mod is installed in another version than the server has', () => {
    const m = mod({ kind: 'install' }, { server_version: '9' });
    expect(kinds(m, exact(false))).toEqual(['install']);
    expect(said(m, exact(false))).toEqual(['haveNone', 'server', 'versionNotFound']);
  });

  it('enables and disables without asking anyone', () => {
    expect(kinds(mod({ kind: 'enable', sha1: 'aa' }))).toEqual(['enable']);
    expect(said(mod({ kind: 'enable', sha1: 'aa' }))).toEqual(['haveOff']);
    const extra = mod({ kind: 'disable', sha1: 'aa', needed_by: [] }, { installed_version: '1.1' });
    expect(kinds(extra)).toEqual(['disable']);
    expect(said(extra)).toEqual(['have', 'serverNone']);
  });
});

suite('searchMayHelp', () => {
  const of = (pattern_id: string) => ({ pattern_id });
  it('a refusal that names its mods leaves nothing to search for', () => {
    expect(searchMayHelp(of('server-mod-mismatch'))).toBe(false);
    expect(searchMayHelp(of('server-mod-check-dropped'))).toBe(true);
    expect(searchMayHelp(of('out-of-memory'))).toBe(true);
    expect(searchMayHelp(null)).toBe(true);
  });
});
