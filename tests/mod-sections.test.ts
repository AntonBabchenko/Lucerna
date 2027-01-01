import { describe, expect, it } from 'vitest';
import type { ModGroupsView } from '$lib/ipc/bindings';
import {
  buildSections,
  layoutSections,
  pageOfSection,
  type Section,
  type SectionKey,
  type SectionLayout,
  sectionResolver,
} from '$lib/mods/installed/mod-sections';

type R = { sha1: string; enabled: boolean; libraryTag: boolean };
const row = (sha1: string, o: Partial<R> = {}): R => ({
  sha1,
  enabled: true,
  libraryTag: false,
  ...o,
});
const view = (o: Partial<ModGroupsView> = {}): ModGroupsView => ({
  groups: [],
  has_pack: true,
  from_pack: [],
  needed: [],
  ...o,
});
const build = (v: ModGroupsView, all: R[], matching = all, filtering = false) => {
  const key = sectionResolver(v);
  return buildSections({
    all,
    matching,
    view: v,
    info: (r) => r,
    keyOf: (r) => key(r.sha1, r.libraryTag),
    filtering,
  });
};
const brief = (s: Section<R>[]) => s.map((x) => [x.key, x.rows.map((r) => r.sha1).join('')]);
// `[a]` is the header of section a.
const drawn = (l: SectionLayout<R>) =>
  l.items.map((p) =>
    p.map((i) => (i.kind === 'header' ? `[${i.section.key}]` : i.row.sha1)).join(' '),
  );

describe('sectionResolver', () => {
  it('puts a jar in the first section that fits', () => {
    const v = view({
      groups: [{ id: 'g', name: 'G', shas: ['own'] }],
      from_pack: ['own', 'lib', 'p'],
      needed: ['own', 'lib', 'p'],
    });
    const of = sectionResolver(v);
    expect(of('own', true)).toBe('group:g');
    expect(of('lib', true)).toBe('libraries');
    // Needed without the tag is a real mod; tagged without the need may be one.
    expect(of('p', false)).toBe('pack');
    expect(of('x', true)).toBe('added');
    expect(sectionResolver(view({ has_pack: false }))('x', false)).toBe('mods');
  });
});

describe('buildSections', () => {
  const v = view({
    groups: [
      { id: 'b', name: 'Building', shas: ['c'] },
      { id: 'v', name: 'Video', shas: [] },
    ],
    from_pack: ['a', 'd'],
    needed: ['l'],
  });
  const all = [
    row('a'),
    row('b'),
    row('c', { enabled: false }),
    row('d', { enabled: false }),
    row('l', { libraryTag: true }),
  ];

  it('keeps the order: groups, added, from the pack, libraries', () => {
    expect(brief(build(v, all))).toEqual([
      ['group:b', 'c'],
      ['group:v', ''],
      ['added', 'b'],
      ['pack', 'ad'],
      ['libraries', 'l'],
    ]);
  });

  it('counts the whole section under a filter and drops what has no match', () => {
    const s = build(v, all, [all[0]], true);
    expect(brief(s)).toEqual([['pack', 'a']]);
    expect(s[0]).toMatchObject({ total: 2, off: 1 });
  });

  it('draws the one automatic section of a small profile', () => {
    expect(brief(build(view({ has_pack: false }), [row('a')]))).toEqual([['mods', 'a']]);
  });
});

describe('layoutSections', () => {
  const section = (key: SectionKey, shas: string): Section<R> => ({
    key,
    group: null,
    rows: [...shas].map((s) => row(s)),
    total: shas.length,
    off: 0,
  });
  const closed =
    (...keys: SectionKey[]) =>
    (k: SectionKey) =>
      !keys.includes(k);

  it('repeats the header of a section that continues on the next page', () => {
    const l = layoutSections([section('added', 'ab'), section('pack', 'cde')], closed(), 3);
    expect(drawn(l)).toEqual(['[added] a b [pack] c', '[pack] d e']);
    expect(l.pages.map((p) => p.length)).toEqual([3, 2]);
  });

  it('gives a collapsed section no room, and still counts its rows as matching', () => {
    const l = layoutSections(
      [section('added', 'ab'), section('pack', 'cde'), section('libraries', 'f')],
      closed('pack'),
      3,
    );
    expect(drawn(l)).toEqual(['[added] a b [pack] [libraries] f']);
    expect(l.filtered.map((r) => r.sha1).join('')).toBe('abcdef');
  });

  it('keeps a collapsed or empty header on the page before a boundary', () => {
    const l = layoutSections(
      [section('added', 'ab'), section('group:e', ''), section('pack', 'c')],
      closed(),
      2,
    );
    expect(drawn(l)).toEqual(['[added] a b [group:e]', '[pack] c']);
    const last = layoutSections([section('added', 'ab'), section('pack', 'c')], closed('pack'), 2);
    expect(drawn(last)).toEqual(['[added] a b [pack]']);
  });

  it('is one page with every section collapsed', () => {
    const l = layoutSections([section('added', 'a'), section('pack', 'b')], () => false, 2);
    expect(drawn(l)).toEqual(['[added] [pack]']);
    expect(l.pages).toEqual([[]]);
  });

  it('finds the first page of a section', () => {
    const l = layoutSections([section('added', 'abc'), section('pack', 'de')], closed(), 2);
    expect(pageOfSection(l, 'pack')).toBe(1);
    expect(pageOfSection(l, 'mods')).toBe(0);
  });
});
