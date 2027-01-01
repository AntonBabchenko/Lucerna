// What the comparison of a profile with an own server offers to change, and
// what is ticked at first (spec 2027-01-01 server-mod-mismatch §5).

import type {
  InstanceWithStatus,
  LoaderKind,
  MatchChange,
  ModDifference,
  ServerWithStatus,
} from '$lib/ipc/bindings';
import { coreToLoaderKind } from '$lib/servers/core-display';

/** More than this many mods missing on the server start folded: they rarely matter. */
const EXTRA_OPEN_MAX = 5;

/** A row's key in the selection. Every list is keyed by the jar the row is about. */
export const keyOf = {
  missing: (m: ModDifference['missing'][number]) => `missing:${m.server_sha1}`,
  different: (m: ModDifference['different'][number]) => `different:${m.old_sha1}`,
  extra: (m: ModDifference['extra'][number]) => `extra:${m.sha1}`,
};

// The server named it, or the profile would have the mod twice and not start.
const mustGo = (m: ModDifference['extra'][number]) => m.named || m.duplicate;

/** Missing and different mods are ticked; an extra one only when it has to go. */
export function initialSelection(d: ModDifference): string[] {
  return [
    ...d.missing.map(keyOf.missing),
    ...d.different.map(keyOf.different),
    ...d.extra.filter(mustGo).map(keyOf.extra),
  ];
}

export function toChange(d: ModDifference, picked: ReadonlySet<string>): MatchChange {
  const missing = d.missing.filter((m) => picked.has(keyOf.missing(m)));
  return {
    add: missing.filter((m) => m.switched_off === null).map((m) => m.server_sha1),
    enable: missing.flatMap((m) => (m.switched_off === null ? [] : [m.switched_off])),
    replace: d.different
      .filter((m) => picked.has(keyOf.different(m)))
      .map((m) => ({ old_sha1: m.old_sha1, server_sha1: m.server_sha1 })),
    disable: d.extra.filter((m) => picked.has(keyOf.extra(m))).map((m) => m.sha1),
  };
}

export function hasDifference(d: ModDifference): boolean {
  return d.missing.length + d.different.length + d.extra.length > 0;
}

export function extraStartsOpen(d: ModDifference): boolean {
  return d.extra.length <= EXTRA_OPEN_MAX || d.extra.some(mustGo);
}

// Quilt loads Fabric mods, so the two fit each other (the backend compares them too).
const family = (l: LoaderKind): LoaderKind => (l === 'quilt' ? 'fabric' : l);

/** The profiles worth comparing with `server`: the same Minecraft version and family of
 *  loaders, the one tied to this server first. */
export function fittingProfiles(
  server: ServerWithStatus,
  instances: InstanceWithStatus[],
): InstanceWithStatus[] {
  const loader = coreToLoaderKind(server.loader);
  if (loader === null) return [];
  const tied = (i: InstanceWithStatus) =>
    i.created_from_server === server.id || server.created_from_instance === i.id;
  const fit = instances.filter(
    (i) => i.mc_version === server.mc_version && family(i.loader) === family(loader),
  );
  return [...fit.filter(tied), ...fit.filter((i) => !tied(i))];
}

/** All of the server's mods are here; the profile only has mods of its own on top. */
export const onlyExtra = (d: ModDifference): boolean =>
  d.missing.length + d.different.length + d.unread.length === 0 && d.extra.length > 0;
