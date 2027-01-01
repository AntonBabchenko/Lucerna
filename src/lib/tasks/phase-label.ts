// Per-kind "what is the task DOING right now" text — the thing the strip
// dropped when it moved off the event-driven per-surface components. Those
// components (`$lib/install/PhaseStatusRow.svelte`'s `phaseLabel()` /
// `modPhaseLabel()`, `$lib/ops/OperationsView.svelte`'s `importPhaseLabel()`
// + its clone/launcher-import inline phase text) each hand-rolled a switch
// over ONE kind's raw phase enum. This module is the same mapping, moved
// here and reindexed by `TaskKind` so every task surface (bottom strip,
// expanded panel, eventually the report modal) can share it — see the
// module doc comment on `./types.ts`.
//
// Deliberately reuses the i18n keys those components already had rather
// than inventing parallel copy: `install.phase.*`, `install.modPhase.*`,
// `modpacks.import.progress.phase*`, `instances.import.phase.*`,
// `instance.clone.copying`, and (a mapping the two deleted components never
// had, found instead in `$lib/settings/DataLocationProgressDialog.svelte`,
// which is NOT being deleted — it is the modal a `data-migration` task
// already owns) `settings.storage.dataLocation.progress.*`.
//
// `Task.phase` is only the raw backend discriminant string (see
// `registry.svelte.ts`'s adapters, which reduce the wire union down to its
// `.phase` tag before storing it) — never the full tagged-union payload. Two
// consequences follow directly from that:
//
// 1. `pack-import`/`pack-update`'s `installing_file` phase needs `{fileName}`
//    to fill `modpacks.import.progress.phaseInstallingFile`, and nothing on
//    `Task` carries it (the adapter's `translateProgress` discards
//    `ModpackProgress`'s `file_name` field along with the rest of the
//    tagged union). Rather than interpolate a blank/invented name, that one
//    phase renders no text — the strip still shows the kind label plus
//    whatever byte/file progress is flowing, just no phase line for this
//    one tick.
// 2. `creating_instance` needs `{name}`, which `Task.title` already carries
//    (the adapters set `title` to the same pack/instance name the backend's
//    `name` field would report), so that one substitutes cleanly.
//
// Every `TaskKind` gets a deliberate entry, `null` included: a kind whose
// raw phase space has no existing i18n mapping to reuse (verify, repair —
// no per-`VerifyPhase` text ever existed in the old UI; server-upload — the
// raw phase IS a file path, not a translatable enum; app-update — the
// adapter never sets `phase` at all) is `null` here, not a fallthrough
// default, so a future kind added to `TASK_KINDS` without a considered
// choice fails to compile.
import type { Translate } from '$lib/i18n/typed';
import { categoryLabelKey } from '$lib/instances/import/category-display';
import type { ContentCategory } from '$lib/ipc/bindings';
import type { Task, TaskKind } from './types';

const CONTENT_CATEGORIES: readonly ContentCategory[] = [
  'mods',
  'config',
  'saves',
  'resource_packs',
  'shaderpacks',
  'options_txt',
];

function isContentCategory(value: string): value is ContentCategory {
  return (CONTENT_CATEGORIES as readonly string[]).includes(value);
}

type PhaseLabelFn = (tr: Translate, task: Task) => string | null;

/** `install.phase.*` — mirrors `PhaseStatusRow.svelte`'s `phaseLabel()`. */
function gameInstallPhase(tr: Translate, task: Task): string | null {
  switch (task.phase) {
    case 'manifest':
      return tr('install.phase.manifest');
    case 'forge_install':
      return tr('install.phase.forge_install');
    case 'jre':
      return tr('install.phase.jre');
    case 'libraries':
      return tr('install.phase.libraries');
    case 'assets':
      return tr('install.phase.assets');
    case 'client':
      return tr('install.phase.client');
    case 'complete':
      return tr('install.phase.complete');
    default:
      return null;
  }
}

/** `tasks.phase.gamePrepare.*` — what `$lib/launch/prepare` is doing before the
 *  game starts: asking (no phase yet), then downloading one of two things. */
function gamePreparePhase(tr: Translate, task: Task): string | null {
  switch (task.phase) {
    case null:
      return tr('tasks.phase.gamePrepare.checking');
    case 'game_files':
      return tr('tasks.phase.gamePrepare.gameFiles');
    case 'java':
      return tr('tasks.phase.gamePrepare.java');
    default:
      return null;
  }
}

/** `install.modPhase.*` — shared by `mod-install` and `mod-update`, which
 *  both stream the same `ModInstallProgress['phase']` space. Mirrors
 *  `PhaseStatusRow.svelte`'s `modPhaseLabel()`. */
function modInstallPhase(tr: Translate, task: Task): string | null {
  switch (task.phase) {
    case 'downloading':
      return tr('install.modPhase.downloading');
    case 'verifying':
      return tr('install.modPhase.verifying');
    case 'copying':
      return tr('install.modPhase.copying');
    default:
      return null;
  }
}

/** `modpacks.import.progress.phase*` — shared by `pack-import` and
 *  `pack-update`, which both stream `ModpackProgress`. Mirrors
 *  `OperationsView.svelte`'s `importPhaseLabel()`, minus `installing_file`
 *  (see the module doc comment). */
function modpackPhase(tr: Translate, task: Task): string | null {
  switch (task.phase) {
    case 'inspecting':
      return tr('modpacks.import.progress.phaseInspecting');
    case 'creating_instance':
      return tr('modpacks.import.progress.phaseCreatingInstance', { name: task.title });
    case 'installing_file':
      // The key needs `{fileName}`, which the registry's bare `phase: string`
      // cannot carry — see the module doc comment. No text rather than a
      // blank interpolation.
      return null;
    case 'extracting_overrides':
      return task.progress === null
        ? null
        : tr('modpacks.import.progress.phaseExtractingOverrides', {
            current: task.progress.current,
            total: task.progress.total,
          });
    case 'backing_up_world':
      // No count here: the task's progress, shown beside the phase, already
      // counts the worlds done. The world's name rides `ModpackProgress`, which
      // the registry's bare `phase: string` cannot carry (as `installing_file`'s
      // file name).
      return tr('modpacks.import.progress.phaseBackingUpWorlds');
    case 'applying_changes':
      return tr('modpacks.import.progress.phaseApplyingChanges');
    case 'enriching':
      return tr('modpacks.import.progress.phaseEnriching');
    case 'done':
      return tr('modpacks.import.progress.phaseDone');
    default:
      return null;
  }
}

/** `instances.import.phase.*` — all four variants are argument-free, so
 *  `launcher-import` (unlike pack-import) loses nothing by only keeping the
 *  raw phase discriminant. */
function launcherImportPhase(tr: Translate, task: Task): string | null {
  switch (task.phase) {
    case 'creating_instance':
      return tr('instances.import.phase.creating_instance');
    case 'copying':
      return tr('instances.import.phase.copying');
    case 'recovering_identities':
      return tr('instances.import.phase.recovering_identities');
    case 'done':
      return tr('instances.import.phase.done');
    default:
      return null;
  }
}

/** `instance.clone.copying` — the adapter stores the clone step itself as
 *  `phase` (see `adapters/clone.ts`): a content category, whose label comes
 *  from the same `categoryLabelKey` map the launcher-import dialog and clone
 *  dialog already use, or `mod_data`, which has its own line. */
function clonePhase(tr: Translate, task: Task): string | null {
  if (task.phase === 'mod_data' && task.progress !== null) {
    return tr('instance.clone.copyingModData', {
      current: task.progress.current,
      total: task.progress.total,
    });
  }
  if (task.phase === null || task.progress === null || !isContentCategory(task.phase)) {
    return null;
  }
  return tr('instance.clone.copying', {
    category: tr(categoryLabelKey(task.phase)),
    current: task.progress.current,
    total: task.progress.total,
  });
}

/** `settings.storage.dataLocation.progress.*` — reused from
 *  `DataLocationProgressDialog.svelte` (the modal a `data-migration` task
 *  already owns; that component is NOT one of the two being deleted). Its
 *  `null`-phase "preparing" case corresponds exactly to a `data-migration`
 *  task before its first tick: `DataMigrationProgress.phase` is the
 *  `MovePhase` union (`copying | verifying | switching | deleting`) once a
 *  tick arrives, so `Task.phase === null` here only ever means "not ticked
 *  yet". `Task.phase` is a plain string, so a new `MovePhase` member must be
 *  added to this switch by hand; `DataLocationProgressDialog.svelte` is the
 *  compile-checked consumer.
 *
 *  No adapter currently produces a `data-migration` task — the migration is a
 *  blocking modal that owns the screen, so surfacing it in the strip as well
 *  was judged redundant. The kind and this labeller are kept because they are
 *  what makes the `modal` lane testable, and reversing that call should stay a
 *  few lines rather than a resurrection. */
function dataMigrationPhase(tr: Translate, task: Task): string | null {
  switch (task.phase) {
    case null:
      return tr('settings.storage.dataLocation.progress.preparing');
    case 'copying':
      return tr('settings.storage.dataLocation.progress.copying');
    case 'verifying':
      return tr('settings.storage.dataLocation.progress.verifying');
    case 'switching':
      return tr('settings.storage.dataLocation.progress.switching');
    case 'deleting':
      return tr('settings.storage.dataLocation.progress.deleting');
    default:
      return null;
  }
}

/** `tasks.phase.worldMigrate.*` — the five `MigrationPhase` discriminants
 *  `adapters/world-migrate.ts` stores verbatim as `phase`. The one kind with
 *  keys of its own rather than reused copy: no earlier surface ever rendered
 *  a world migration, so there was nothing to reuse. All five are
 *  argument-free — the byte/file counter travels in `progress`, which the
 *  strip renders itself, and the rename path's `moving` and `finalising`
 *  carry no counter at all. */
function worldMigratePhase(tr: Translate, task: Task): string | null {
  switch (task.phase) {
    case 'moving':
      return tr('tasks.phase.worldMigrate.moving');
    case 'copying':
      return tr('tasks.phase.worldMigrate.copying');
    case 'linking':
      return tr('tasks.phase.worldMigrate.linking');
    case 'backups':
      return tr('tasks.phase.worldMigrate.backups');
    case 'finalising':
      return tr('tasks.phase.worldMigrate.finalising');
    default:
      return null;
  }
}

/** `instance.transfer.copying` / `placing` — the adapter stores the engine's
 *  phase (`copying` into the staging folder, then `placing` into the instance). */
function transferPhase(tr: Translate, task: Task): string | null {
  if (task.progress === null) return null;
  const params = { current: task.progress.current, total: task.progress.total };
  if (task.phase === 'copying') return tr('instance.transfer.copying', params);
  if (task.phase === 'placing') return tr('instance.transfer.placing', params);
  return null;
}

/** One deliberate entry per kind — `null` for a kind with no phase
 *  vocabulary to reuse (see the module doc comment for why each is `null`).
 *  `Record<TaskKind, …>` rather than a lookup function: a new kind added to
 *  `TASK_KINDS` without an entry here fails to compile. */
const PHASE_LABEL: Record<TaskKind, PhaseLabelFn | null> = {
  'game-install': gameInstallPhase,
  'game-prepare': gamePreparePhase,
  'mod-install': modInstallPhase,
  'mod-update': modInstallPhase,
  'pack-import': modpackPhase,
  'pack-update': modpackPhase,
  'launcher-import': launcherImportPhase,
  clone: clonePhase,
  verify: null,
  repair: null,
  'server-upload': null,
  'app-update': null,
  'data-migration': dataMigrationPhase,
  'world-migrate': worldMigratePhase,
  transfer: transferPhase,
};

/** The localized "what is this task doing" line for `task`, or `null` when
 *  its kind has no phase vocabulary, its current raw phase isn't one this
 *  module maps, or (pack-import/pack-update's `installing_file`) the
 *  mapping exists but the data it needs was never available. */
export function phaseLabel(tr: Translate, task: Task): string | null {
  const fn = PHASE_LABEL[task.kind];
  return fn === null ? null : fn(tr, task);
}
