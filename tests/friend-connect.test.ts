import { describe, expect, it } from 'vitest';
import {
  type BuildAnswer,
  CONNECT_MODS,
  type ConnectId,
  offer,
  stateOf,
} from '../src/lib/friend/connect';
import type { InstalledMod } from '../src/lib/ipc/bindings';

const row = (id: ConnectId, over: Partial<InstalledMod> = {}): InstalledMod => ({
  filename: `${id}.jar`,
  sha1: `sha-${id}`,
  source: 'modrinth',
  project_id: CONNECT_MODS[id].projectId,
  version_id: 'v',
  name: id,
  version_number: '1',
  installed_at: '',
  enabled: true,
  ...over,
});
const build: BuildAnswer = {
  kind: 'answered',
  build: { version_id: 'v2', version_number: '2.0', beta: true },
};

describe('offer', () => {
  it('leaves out the mod that needs a licence when the friend has none', () => {
    expect(offer('no')).toEqual({ first: 'mcwifipnp', others: ['e4all'] });
  });
  it('offers all three while the question is open or the friend has a licence', () => {
    for (const licence of ['unknown', 'yes'] as const) {
      expect(offer(licence)).toEqual({ first: 'mcwifipnp', others: ['e4mc', 'e4all'] });
    }
  });
});

describe('stateOf', () => {
  it('never calls a site that could not be asked "no build"', () => {
    expect(stateOf('e4mc', [], { kind: 'failed', message: 'offline' })).toEqual({
      kind: 'unknown',
      message: 'offline',
    });
    expect(stateOf('e4mc', [], { kind: 'answered', build: null })).toEqual({ kind: 'no-build' });
    expect(stateOf('e4mc', [], { kind: 'loading' })).toEqual({ kind: 'loading' });
  });

  it('passes on that the build is a beta', () => {
    expect(stateOf('e4all', [], build)).toEqual({
      kind: 'available',
      versionId: 'v2',
      version: '2.0',
      beta: true,
    });
  });

  it('knows an installed and a switched-off mod whatever the site says', () => {
    const failed: BuildAnswer = { kind: 'failed', message: 'offline' };
    expect(stateOf('mcwifipnp', [row('mcwifipnp')], failed)).toEqual({ kind: 'installed' });
    expect(stateOf('mcwifipnp', [row('mcwifipnp', { enabled: false })], failed)).toEqual({
      kind: 'disabled',
      sha1: 'sha-mcwifipnp',
    });
  });

  it('e4mc and e4all keep each other out, in both directions', () => {
    expect(stateOf('e4all', [row('e4mc')], build)).toEqual({ kind: 'blocked', by: 'e4mc' });
    expect(stateOf('e4mc', [row('e4all')], build)).toEqual({ kind: 'blocked', by: 'e4all' });
    // Switching this one on would break the game just the same.
    expect(stateOf('e4mc', [row('e4all'), row('e4mc', { enabled: false })], build)).toEqual({
      kind: 'blocked',
      by: 'e4all',
    });
    expect(stateOf('mcwifipnp', [row('e4mc'), row('e4all')], build).kind).toBe('available');
  });

  it('a switched-off rival does not stand in the way', () => {
    expect(stateOf('e4all', [row('e4mc', { enabled: false })], build).kind).toBe('available');
  });

  it('knows the same mod from another site, or added by hand, by its file', () => {
    for (const source of ['curseforge', null] as const) {
      const by = (id: ConnectId, filename: string) =>
        row(id, { source, project_id: source && '1', filename });
      const e4mc = by('e4mc', 'E4MC-forge-5.0.jar');
      expect(stateOf('e4mc', [e4mc], build)).toEqual({ kind: 'installed' });
      expect(stateOf('e4all', [e4mc], build)).toEqual({ kind: 'blocked', by: 'e4mc' });
      expect(stateOf('e4mc', [by('e4mc', 'jei.jar')], build).kind).toBe('available');
    }
  });

  it('does not take another Modrinth project for one of the three', () => {
    expect(stateOf('e4mc', [row('e4mc', { project_id: 'other' })], build).kind).toBe('available');
  });
});
