import type { ModGroupsView } from '$lib/ipc/bindings';

// The sections of the installed list (spec 2027-01-01 §3.2, §3.5), pure: which section a jar is in,
// what each section counts, and how sections fall on pages.

export type SectionKey = `group:${string}` | 'added' | 'pack' | 'mods' | 'libraries';

/** What the layout needs to know about a row. */
export type SectionRow = {
  sha1: string;
  enabled: boolean;
  /** The platform files it under libraries (`ModSummary.library === true`). */
  libraryTag: boolean;
};

export type Section<R> = {
  key: SectionKey;
  /** The user's group, or null for an automatic section. */
  group: { id: string; name: string } | null;
  /** Its rows that match the search and the chip, in the list's order. */
  rows: R[];
  /** All its mods, whatever the filter. */
  total: number;
  /** How many of them are switched off. */
  off: number;
};

export type PageItem<R> = { kind: 'header'; section: Section<R> } | { kind: 'row'; row: R };

export type SectionLayout<R> = {
  sections: Section<R>[];
  /** Every matching row in section order, collapsed sections included. */
  filtered: R[];
  /** The visible rows of each page. */
  pages: R[][];
  /** The same pages with their headers. */
  items: PageItem<R>[][];
};

export const groupKey = (id: string): SectionKey => `group:${id}`;

/** Answers «which section» for a jar. The first match wins: the user's group, a library another mod
 *  needs, the pack's, and the rest. */
export function sectionResolver(
  view: ModGroupsView,
): (sha1: string, libraryTag: boolean) => SectionKey {
  const groupOf = new Map<string, SectionKey>();
  for (const g of view.groups) for (const sha1 of g.shas) groupOf.set(sha1, groupKey(g.id));
  const needed = new Set(view.needed);
  const fromPack = new Set(view.from_pack);
  return (sha1, libraryTag) => {
    const own = groupOf.get(sha1);
    if (own) return own;
    // The tag alone is wrong too often (JEI and Jade carry it), the need alone names real mods.
    if (libraryTag && needed.has(sha1)) return 'libraries';
    if (!view.has_pack) return 'mods';
    return fromPack.has(sha1) ? 'pack' : 'added';
  };
}

/** The sections to draw. Automatic ones only with a row to show; an empty group of the user's only
 *  while nothing filters the list, so it can still be renamed or deleted. */
export function buildSections<R>(opts: {
  all: readonly R[];
  matching: readonly R[];
  view: ModGroupsView;
  info: (row: R) => SectionRow;
  keyOf: (row: R) => SectionKey;
  filtering: boolean;
}): Section<R>[] {
  const { all, matching, view, info, keyOf, filtering } = opts;
  const sections = new Map<SectionKey, Section<R>>();
  const add = (key: SectionKey, group: Section<R>['group'] = null) =>
    sections.set(key, { key, group, rows: [], total: 0, off: 0 });
  for (const g of view.groups) add(groupKey(g.id), { id: g.id, name: g.name });
  if (view.has_pack) {
    add('added');
    add('pack');
  } else {
    add('mods');
  }
  add('libraries');
  for (const row of all) {
    const s = sections.get(keyOf(row));
    if (!s) continue;
    s.total += 1;
    if (!info(row).enabled) s.off += 1;
  }
  for (const row of matching) sections.get(keyOf(row))?.rows.push(row);
  return [...sections.values()].filter(
    (s) => s.rows.length > 0 || (s.group !== null && !filtering),
  );
}

/** Split sections over pages of `pageSize` ROWS: headers take no place of a row. A page repeats the
 *  header of a section that continues on it; a collapsed or empty section keeps its header where it
 *  falls — at a boundary, on the page before it. */
export function layoutSections<R>(
  sections: Section<R>[],
  isOpen: (key: SectionKey) => boolean,
  pageSize: number,
): SectionLayout<R> {
  const pages: R[][] = [[]];
  const items: PageItem<R>[][] = [[]];
  for (const section of sections) {
    const header: PageItem<R> = { kind: 'header', section };
    if (!isOpen(section.key) || section.rows.length === 0) {
      items[items.length - 1].push(header);
      continue;
    }
    let headed = false;
    for (const row of section.rows) {
      if (pages[pages.length - 1].length >= pageSize) {
        pages.push([]);
        items.push([]);
        headed = false;
      }
      if (!headed) items[items.length - 1].push(header);
      headed = true;
      pages[pages.length - 1].push(row);
      items[items.length - 1].push({ kind: 'row', row });
    }
  }
  return { sections, filtered: sections.flatMap((s) => s.rows), pages, items };
}

/** The first page that shows the section's header; 0 when none does. */
export function pageOfSection<R>(layout: SectionLayout<R>, key: SectionKey): number {
  return Math.max(
    0,
    layout.items.findIndex((p) => p.some((i) => i.kind === 'header' && i.section.key === key)),
  );
}
