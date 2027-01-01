import { describe, expect, it } from 'vitest';
import type { InstanceWithStatus, ModDifference, ServerWithStatus } from '$lib/ipc/bindings';
import {
  extraStartsOpen,
  fittingProfiles,
  hasDifference,
  initialSelection,
  toChange,
} from '$lib/servers/compare/selection';

const extra = (sha1: string, named = false, duplicate = false) => ({
  name: sha1,
  version: '1',
  sha1,
  needed_by: [],
  named,
  duplicate,
});
const difference: ModDifference = {
  missing: [
    { name: 'A', version: '1', server_sha1: 'sa', switched_off: null, named: false },
    { name: 'B', version: '1', server_sha1: 'sb', switched_off: 'pb', named: true },
  ],
  different: [{ name: 'C', old_sha1: 'pc', server_sha1: 'sc', have: '1', want: '2', named: false }],
  extra: [extra('pd'), extra('pe', true)],
  unread: [],
};

describe('the comparison with an own server', () => {
  it('ticks missing and different mods, and an extra one only when the server named it', () => {
    expect(initialSelection(difference)).toEqual([
      'missing:sa',
      'missing:sb',
      'different:pc',
      'extra:pe',
    ]);
  });

  it('copies a missing mod, switches on one that is only off, and leaves the unticked alone', () => {
    expect(toChange(difference, new Set(initialSelection(difference)))).toEqual({
      add: ['sa'],
      enable: ['pb'],
      replace: [{ old_sha1: 'pc', server_sha1: 'sc' }],
      disable: ['pe'],
    });
    expect(toChange(difference, new Set())).toEqual({
      add: [],
      enable: [],
      replace: [],
      disable: [],
    });
  });

  it('ticks a second jar of a mod the server has: the game does not start with both', () => {
    const d = { ...difference, extra: [extra('pd'), extra('pf', false, true)] };
    expect(initialSelection(d)).toContain('extra:pf');
    expect(initialSelection(d)).not.toContain('extra:pd');
  });

  it('folds a long list of harmless extras, unless one was named', () => {
    const many = ['1', '2', '3', '4', '5', '6'].map((s) => extra(s));
    expect(extraStartsOpen({ ...difference, extra: many.slice(0, 5) })).toBe(true);
    expect(extraStartsOpen({ ...difference, extra: many })).toBe(false);
    expect(extraStartsOpen({ ...difference, extra: [...many, extra('7', true)] })).toBe(true);
    expect(extraStartsOpen({ ...difference, extra: [...many, extra('7', false, true)] })).toBe(
      true,
    );
  });

  it('counts unreadable jars as no difference', () => {
    expect(hasDifference({ missing: [], different: [], extra: [], unread: ['x.jar'] })).toBe(false);
  });
});

describe('profiles that can fit a server', () => {
  const inst = (id: string, over: Partial<InstanceWithStatus> = {}) =>
    ({
      id,
      name: id,
      mc_version: '1.21.1',
      loader: 'fabric',
      created_from_server: null,
      ...over,
    }) as InstanceWithStatus;
  const server = (over: Partial<ServerWithStatus> = {}) =>
    ({
      id: 'srv',
      mc_version: '1.21.1',
      loader: 'fabric',
      created_from_instance: null,
      ...over,
    }) as ServerWithStatus;
  const ids = (s: ServerWithStatus, l: InstanceWithStatus[]) =>
    fittingProfiles(s, l).map((i) => i.id);

  it('takes the same Minecraft version and loader family, Quilt with Fabric', () => {
    const list = [
      inst('a'),
      inst('quilt', { loader: 'quilt' }),
      inst('forge', { loader: 'forge' }),
      inst('old', { mc_version: '1.20.1' }),
    ];
    expect(ids(server(), list)).toEqual(['a', 'quilt']);
  });

  it('puts the profile tied to the server first, whichever was made from which', () => {
    const list = [inst('a'), inst('made', { created_from_server: 'srv' })];
    expect(ids(server(), list)).toEqual(['made', 'a']);
    expect(ids(server({ created_from_instance: 'b' }), [inst('a'), inst('b')])).toEqual(['b', 'a']);
  });

  it('has none for a server without a mod loader', () => {
    expect(ids(server({ loader: 'paper' }), [inst('a')])).toEqual([]);
  });
});
