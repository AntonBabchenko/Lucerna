import { SvelteMap } from 'svelte/reactivity';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({
  modsGroupsExist: vi.fn(),
  modsGroupsView: vi.fn(),
  modsGroupAssign: vi.fn(),
  modsGroupRename: vi.fn(),
  modsGroupMove: vi.fn(),
  modsGroupDelete: vi.fn(),
}));
vi.mock('$lib/ipc/bindings', () => ({ commands: mocks }));
vi.mock('$lib/ipc/format-error', () => ({ formatError: (e: unknown) => String(e) }));

import type { ModGroupsView } from '$lib/ipc/bindings';
import type { Row } from '$lib/mods/installed/installed-data.svelte';
import { createModGroups } from '$lib/mods/installed/mod-groups.svelte';

const row = (sha1: string, project: string | null = null): Row =>
  ({
    summary: null,
    installed: { sha1, enabled: true, source: project ? 'modrinth' : null, project_id: project },
  }) as unknown as Row;
const view = (o: Partial<ModGroupsView> = {}): ModGroupsView => ({
  groups: [],
  has_pack: true,
  from_pack: [],
  needed: [],
  ...o,
});
const ok = (data: unknown) => ({ status: 'ok', data });
const settle = () => new Promise((r) => setTimeout(r, 0));
const KEY = 'lucerna.modGroupsView';

// The view's inputs, reactive outside a component.
function mount(rows: Row[], id: string | null = 'i') {
  const state = new SvelteMap<string, unknown>([
    ['id', id],
    ['rows', rows],
    ['listed', true],
  ]);
  const groups = createModGroups(
    () => state.get('id') as string | null,
    () => state.get('rows') as Row[],
    () => state.get('listed') as boolean,
  );
  mounted.push(groups);
  const sections = (filtering = false) =>
    groups
      .arrange(state.get('rows') as Row[], { filtering, pageSize: 50 })
      ?.items[0].map((i) => (i.kind === 'header' ? `[${i.section.key}]` : i.row.installed.sha1))
      .join(' ') ?? null;
  return { state, groups, sections };
}
const mounted: { dispose(): void }[] = [];

describe('createModGroups', () => {
  beforeEach(() => {
    vi.resetAllMocks();
    localStorage.clear();
    mocks.modsGroupsExist.mockResolvedValue(ok(false));
    mocks.modsGroupsView.mockResolvedValue(ok(view({ from_pack: ['a'] })));
  });
  afterEach(() => {
    for (const g of mounted.splice(0)) g.dispose();
  });

  it('is off, and opens no jar, for a profile without groups', async () => {
    const { groups, sections } = mount([row('a')]);
    await settle();
    expect(groups.on).toBe(false);
    expect(sections()).toBeNull();
    expect(mocks.modsGroupsView).not.toHaveBeenCalled();
  });

  it('is on by itself when the profile already has groups', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    const { groups, sections } = mount([row('a'), row('b')]);
    await settle();
    expect(groups.on).toBe(true);
    expect(sections()).toBe('[added] b [pack] a');
  });

  it('remembers the choice and the closed sections of each profile', async () => {
    const first = mount([row('a'), row('b')]);
    await settle();
    first.groups.toggle();
    await settle();
    first.groups.setCollapsed('pack', true);
    expect(first.sections()).toBe('[added] b [pack]');
    // A match never hides behind a caret, and the choice survives the search.
    expect(first.sections(true)).toBe('[added] b [pack] a');
    expect(first.sections()).toBe('[added] b [pack]');

    mocks.modsGroupsExist.mockClear();
    const again = mount([row('a'), row('b')]);
    await settle();
    expect(again.sections()).toBe('[added] b [pack]');
    expect(mocks.modsGroupsExist).not.toHaveBeenCalled();
    again.state.set('id', 'other');
    await settle();
    expect(again.groups.on).toBe(false);
  });

  it('ignores a damaged memory', async () => {
    localStorage.setItem(KEY, '{"i":{"on":"yes"},"j":null}');
    const { groups } = mount([row('a')]);
    await settle();
    expect(groups.on).toBe(false);
  });

  it('says why the groups cannot be read instead of showing none', async () => {
    mocks.modsGroupsExist.mockResolvedValue({ status: 'error', error: 'damaged' });
    mocks.modsGroupsView.mockResolvedValue({ status: 'error', error: 'damaged' });
    const { groups, sections } = mount([row('a')]);
    await settle();
    expect(groups.on).toBe(true);
    expect(groups.error).toBe('damaged');
    expect(groups.pending).toBe(false);
    expect(sections()).toBeNull();

    mocks.modsGroupsView.mockResolvedValue(ok(view()));
    await groups.reload();
    expect(groups.error).toBeNull();
    expect(sections()).toBe('[added] a');
  });

  it('treats a call that throws as a failure, not as an endless wait', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    mocks.modsGroupsView.mockRejectedValue(new Error('gone'));
    const { groups } = mount([row('a')]);
    await settle();
    expect([groups.pending, groups.error]).toEqual([false, 'gone']);
  });

  it('reads again after each load of the list, and only the latest answer counts', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    const { state, sections } = mount([row('a')]);
    await settle();
    let late = (_: unknown) => {};
    mocks.modsGroupsView.mockReturnValueOnce(new Promise((r) => (late = r)));
    state.set('rows', [row('a'), row('b')]);
    await settle();
    // The sections stay while the new answer is on its way.
    expect(sections()).toBe('[added] b [pack] a');
    mocks.modsGroupsView.mockResolvedValue(ok(view({ from_pack: ['a', 'b'] })));
    state.set('rows', [row('a'), row('b')]);
    await settle();
    late(ok(view()));
    await settle();
    expect(sections()).toBe('[pack] a b');
  });

  it('waits for the list of the current profile', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    const { state } = mount([]);
    state.set('listed', false);
    await settle();
    expect(mocks.modsGroupsView).not.toHaveBeenCalled();
    state.set('listed', true);
    await settle();
    expect(mocks.modsGroupsView).toHaveBeenCalledTimes(1);
  });

  it('keeps an updated mod in its section until the next answer', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    const { state, sections } = mount([row('a', 'P')]);
    await settle();
    mocks.modsGroupsView.mockReturnValue(new Promise(() => {}));
    state.set('rows', [row('a2', 'P'), row('new', 'N')]);
    await settle();
    expect(sections()).toBe('[added] new [pack] a2');
  });

  it('shows an edit from its own answer, and keeps the groups when it fails', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    const { groups, sections } = mount([row('a'), row('b')]);
    await settle();
    const grouped = view({ groups: [{ id: 'g', name: 'G', shas: ['b'] }], from_pack: ['a'] });
    mocks.modsGroupAssign.mockResolvedValue(ok(grouped));
    expect(await groups.assign(['b'], { kind: 'new', name: 'G' })).toBeNull();
    expect(mocks.modsGroupAssign).toHaveBeenCalledWith('i', ['b'], { kind: 'new', name: 'G' });
    expect(sections()).toBe('[group:g] b [pack] a');

    mocks.modsGroupRename.mockResolvedValue({ status: 'error', error: 'taken' });
    expect(await groups.rename('g', 'H')).toBe('taken');
    expect(groups.error).toBeNull();
    expect(sections()).toBe('[group:g] b [pack] a');
  });

  it('drops an edit answered after the profile changed', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    const { state, groups } = mount([row('a')]);
    await settle();
    let late = (_: unknown) => {};
    mocks.modsGroupDelete.mockReturnValue(new Promise((r) => (late = r)));
    const done = groups.remove('g');
    mocks.modsGroupsExist.mockResolvedValue(ok(false));
    state.set('id', 'other');
    await settle();
    late(ok(view({ groups: [{ id: 'x', name: 'X', shas: [] }] })));
    expect(await done).toBeNull();
    expect(groups.groups).toEqual([]);
  });

  it('asks again when an edit overtook a read', async () => {
    mocks.modsGroupsExist.mockResolvedValue(ok(true));
    const { state, groups } = mount([row('a')]);
    await settle();
    let stale = (_: unknown) => {};
    mocks.modsGroupsView.mockReturnValueOnce(new Promise((r) => (stale = r)));
    state.set('rows', [row('a')]);
    await settle();
    const after = view({ groups: [{ id: 'g', name: 'G', shas: [] }] });
    mocks.modsGroupsView.mockResolvedValue(ok(after));
    mocks.modsGroupAssign.mockResolvedValue(ok(after));
    await groups.assign([], { kind: 'new', name: 'G' });
    stale(ok(view()));
    await settle();
    expect(groups.groups.map((g) => g.name)).toEqual(['G']);
  });
});
