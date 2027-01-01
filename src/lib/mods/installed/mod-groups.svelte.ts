import { untrack } from 'svelte';
import {
  commands,
  type GroupTarget,
  type Error as IpcError,
  type ModGroupsView,
  type MoveDirection,
} from '$lib/ipc/bindings';
import { formatError } from '$lib/ipc/format-error';
import type { Row } from './installed-data.svelte';
import {
  buildSections,
  groupKey,
  layoutSections,
  type SectionKey,
  type SectionLayout,
  sectionResolver,
} from './mod-sections';
import { modKey } from './row-utils';

// Whether a profile's list is split into sections, and which ones are closed. How the list looks,
// not what the profile is, so it lives in the webview (the `attentionCollapse` idiom): a click on a
// caret writes nothing into the profile, and losing it costs one click.
const KEY = 'lucerna.modGroupsView';
type Remembered = { on: boolean; collapsed: string[] };

function readRemembered(): Record<string, Remembered> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    if (parsed === null || typeof parsed !== 'object') return {};
    return Object.fromEntries(
      Object.entries(parsed as Record<string, Partial<Remembered> | null>).flatMap(([id, v]) =>
        typeof v?.on === 'boolean'
          ? [
              [
                id,
                {
                  on: v.on,
                  collapsed: Array.isArray(v.collapsed)
                    ? v.collapsed.filter((k): k is string => typeof k === 'string')
                    : [],
                },
              ],
            ]
          : [],
      ),
    );
  } catch {
    return {}; // unreadable = nothing remembered
  }
}

type Result<T> = { status: 'ok'; data: T } | { status: 'error'; error: IpcError };

/** The answer, or why there is none. A call that throws is a failure too, never a spinner left on. */
async function ask<T>(
  call: () => Promise<Result<T>>,
): Promise<{ ok: true; data: T } | { ok: false; reason: string }> {
  try {
    const r = await call();
    return r.status === 'ok'
      ? { ok: true, data: r.data }
      : { ok: false, reason: formatError(r.error) };
  } catch (e) {
    return { ok: false, reason: e instanceof Error ? e.message : String(e) };
  }
}

type Facts = {
  view: ModGroupsView;
  /** The jars the answer was asked about. */
  known: Set<string>;
  /** Project → one of its jars then, for a jar that came after the answer. */
  byProject: Map<string, { sha1: string; libraryTag: boolean }>;
};

const libraryTag = (r: Row): boolean => r.summary?.library === true;
const projectOf = (r: Row): string =>
  modKey(r.installed.source, r.installed.project_id, r.installed.sha1);

// Owns the sections of the installed list (spec 2027-01-01-mod-groups): whether they are on, what
// they are built from, the user's edits, and the arrangement `createInstalledFilters` pages by.
// `isListed` = the rows are the current profile's list, loaded.
export function createModGroups(
  getInstanceId: () => string | null,
  getRows: () => Row[],
  isListed: () => boolean,
) {
  let remembered = $state.raw<Record<string, Remembered>>(readRemembered());
  // Nothing remembered: on when the profile has groups of its own (a clone, a moved folder).
  let onByDefault = $state(false);
  let facts = $state.raw<Facts | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  // Only the latest read commits.
  let seq = 0;

  const mine = $derived.by(() => {
    const id = getInstanceId();
    return id === null ? null : (remembered[id] ?? null);
  });
  const on = $derived(getInstanceId() !== null && (mine?.on ?? onByDefault));
  const collapsed = $derived(new Set(mine?.collapsed ?? []));

  function remember(change: Partial<Remembered>): void {
    const id = getInstanceId();
    if (id === null) return;
    const next = { ...remembered, [id]: { on, collapsed: [...collapsed], ...change } };
    remembered = next;
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch {
      /* localStorage unavailable — the choice lives until the window closes */
    }
  }

  function commit(view: ModGroupsView, rows: Row[]): void {
    facts = {
      view,
      known: new Set(rows.map((r) => r.installed.sha1)),
      byProject: new Map(
        rows.map((r) => [projectOf(r), { sha1: r.installed.sha1, libraryTag: libraryTag(r) }]),
      ),
    };
    error = null;
  }

  async function reload(): Promise<void> {
    const id = getInstanceId();
    if (id === null || !on) return;
    const ticket = ++seq;
    const rows = getRows();
    loading = true;
    const r = await ask(() => commands.modsGroupsView(id));
    if (ticket !== seq) return;
    loading = false;
    if (r.ok) {
      commit(r.data, rows);
    } else {
      // Never drawn from what was true before, nor as if there were no groups: a plain list that
      // says why.
      facts = null;
      error = r.reason;
    }
  }

  async function askDefault(id: string): Promise<void> {
    const r = await ask(() => commands.modsGroupsExist(id));
    // Could not tell counts as on: the read that follows says what is wrong.
    if (getInstanceId() === id) onByDefault = r.ok ? r.data : true;
  }

  /** Run an edit. Null = done; else why not, with the groups left as they were. */
  async function edit(
    call: (id: string) => Promise<Result<ModGroupsView>>,
  ): Promise<string | null> {
    const id = getInstanceId();
    if (id === null) return null;
    const rows = getRows();
    const r = await ask(() => call(id));
    if (!r.ok) return r.reason;
    if (getInstanceId() !== id) return null;
    commit(r.data, rows);
    // A read in flight may have looked before this edit was written; ask again after it.
    if (loading) void reload();
    return null;
  }

  // Which section a row is in. A jar newer than the answer (an update just landed) takes its
  // project's section until the next one, so it does not jump through another section and back.
  const keyOf = $derived.by(() => {
    const f = facts;
    if (!f) return null;
    const of = sectionResolver(f.view);
    return (r: Row): SectionKey => {
      const before = f.known.has(r.installed.sha1) ? undefined : f.byProject.get(projectOf(r));
      return before ? of(before.sha1, before.libraryTag) : of(r.installed.sha1, libraryTag(r));
    };
  });

  function arrange(
    matching: Row[],
    view: { filtering: boolean; pageSize: number },
  ): SectionLayout<Row> | null {
    if (!on || !facts || !keyOf) return null;
    const sections = buildSections({
      all: getRows(),
      matching,
      view: facts.view,
      info: (r) => ({
        sha1: r.installed.sha1,
        enabled: r.installed.enabled,
        libraryTag: libraryTag(r),
      }),
      keyOf,
      filtering: view.filtering,
    });
    // A match never hides behind a caret: a search or a chip opens every section.
    return layoutSections(sections, (k) => view.filtering || !collapsed.has(k), view.pageSize);
  }

  let stopEffects: (() => void) | null = null;
  try {
    stopEffects = $effect.root(() => {
      $effect(() => {
        const id = getInstanceId();
        untrack(() => {
          seq += 1;
          facts = null;
          error = null;
          loading = false;
          onByDefault = false;
          if (id !== null && !remembered[id]) void askDefault(id);
        });
      });
      // After every load of the list: a mod added, updated, switched or removed.
      $effect(() => {
        void getRows();
        if (!on || !isListed()) return;
        untrack(() => void reload());
      });
    });
  } catch {
    /* no Svelte runtime — inert */
  }

  return {
    get on() {
      return on;
    },
    /** Asked and not answered yet, with nothing to show meanwhile. */
    get pending() {
      return on && loading && facts === null;
    },
    get error() {
      return on ? error : null;
    },
    /** The user's groups, in their order; empty until known. */
    get groups() {
      return facts?.view.groups ?? [];
    },
    /** The sections are drawn, so a mod can be put into a group. */
    get ready() {
      return on && facts !== null;
    },
    toggle(): void {
      remember({ on: !on });
      if (!on) {
        seq += 1; // an answer still on its way is not wanted
        loading = false;
        facts = null;
        error = null;
      }
    },
    isCollapsed: (key: SectionKey): boolean => collapsed.has(key),
    setCollapsed(key: SectionKey, closed: boolean): void {
      if (closed === collapsed.has(key)) return;
      remember({
        collapsed: closed ? [...collapsed, key] : [...collapsed].filter((k) => k !== key),
      });
    },
    /** The section a row is in, or null while the list has none. */
    sectionOf: (r: Row): SectionKey | null => (on && keyOf ? keyOf(r) : null),
    reload,
    arrange,
    assign: (shas: string[], target: GroupTarget) =>
      edit((id) => commands.modsGroupAssign(id, shas, target)),
    rename: (group: string, name: string) =>
      edit((id) => commands.modsGroupRename(id, group, name)),
    move: (group: string, direction: MoveDirection) =>
      edit((id) => commands.modsGroupMove(id, group, direction)),
    async remove(group: string): Promise<string | null> {
      const why = await edit((id) => commands.modsGroupDelete(id, group));
      const key = groupKey(group);
      if (why === null && collapsed.has(key))
        remember({ collapsed: [...collapsed].filter((k) => k !== key) });
      return why;
    },
    dispose() {
      seq += 1;
      stopEffects?.();
    },
  };
}
