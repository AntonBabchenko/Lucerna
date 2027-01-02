// Playwright helper: inject a fake window.__TAURI_INTERNALS__ before the
// page loads any scripts so that the SvelteKit app can mount in plain
// Chromium (no Rust backend).
//
// How Tauri 2 IPC works in the browser:
//   @tauri-apps/api/core's `invoke()` calls
//   `window.__TAURI_INTERNALS__.invoke(cmd, args, options)`.
//   tauri-specta-generated commands pass the raw snake_case command name
//   (e.g. "list_accounts") — no "plugin:tauri-specta|" prefix.
//
//   @tauri-apps/api/event's `listen()` calls
//   `window.__TAURI_INTERNALS__.invoke('plugin:event|listen', ...)` and
//   stores a numeric handler id returned by `transformCallback`. For
//   tests we never fire real events, so listen() just returns an unlisten
//   no-op.
//
// All handlers return valid empty/default shapes so the UI mounts without
// throwing. Unknown commands return null, which is NOT a safe default: a
// Result command then reads as `{ status: 'ok', data: null }`, and the UI,
// typed to non-null data, dereferences it. A command the surface under test
// reads needs a real-shaped handler here. An uncaught error inside a Svelte
// effect does more than log: the effects queued after it in that flush are
// skipped, and some never run at all (docs/UI-TESTING.md).

import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Page } from '@playwright/test';
import type { ServerWithStatus_Serialize } from '../../src/lib/ipc/bindings';

// The app's onboarding tour version, derived from the single source of truth
// (`export const TOUR_VERSION = '…'` in src/lib/onboarding/state.svelte.ts)
// rather than hard-coded here. That module can't be imported directly: it is a
// Svelte runes module that pulls in `$lib` aliases Playwright's tsconfig does
// not resolve. So we read the source text and extract the literal. If the
// constant is ever renamed or removed, this throws LOUDLY at test-setup time
// instead of silently pinning a stale version (which would leave the first-run
// tour ACTIVE and break every click-driven e2e). Keeping it derived means a
// TOUR_VERSION bump can never silently desync the mock.
function resolveTourVersion(): string {
  const here = dirname(fileURLToPath(import.meta.url));
  const statePath = join(here, '../../src/lib/onboarding/state.svelte.ts');
  const src = readFileSync(statePath, 'utf8');
  const match = src.match(/export\s+const\s+TOUR_VERSION\s*=\s*['"]([^'"]+)['"]/);
  if (!match) {
    throw new Error(
      `mock-ipc: could not find "export const TOUR_VERSION = '…'" in ${statePath}. ` +
        'The onboarding tour-version source of truth moved or was renamed — update ' +
        'resolveTourVersion() so the mock IPC keeps reporting the tour as completed.',
    );
  }
  return match[1];
}

// The per-surface *contextual* tours (ContextualTour.svelte) are gated by
// versioned localStorage keys (`ftl.tour.<id>.<version>.done`), independent of
// the main tour above. In a fresh browser those keys are absent, so opening any
// toured surface (the Settings tab, Add-ons, …) auto-fires its tour and its popover can
// sit over the control a click-driven spec is trying to reach. Seed every key
// as "done" so contextual tours never fire in e2e. Derived from the app's
// `TOUR_VERSION` map (same don't-hard-code rationale as resolveTourVersion) so a
// version bump can't silently desync and re-break the specs.
function resolveContextualTourKeys(): string[] {
  const here = dirname(fileURLToPath(import.meta.url));
  const p = join(here, '../../src/lib/onboarding/contextual-tours.ts');
  const src = readFileSync(p, 'utf8');
  const block = src.match(/const TOUR_VERSION\s*:[^{]*\{([\s\S]*?)\}/);
  if (!block) {
    throw new Error(
      `mock-ipc: could not find the contextual TOUR_VERSION map in ${p}. ` +
        'The contextual-tour version source moved or was renamed — update ' +
        'resolveContextualTourKeys() so e2e keeps suppressing contextual tours.',
    );
  }
  const keys: string[] = [];
  for (const m of block[1].matchAll(/(\w+)\s*:\s*['"]([^'"]+)['"]/g)) {
    keys.push(`ftl.tour.${m[1]}.${m[2]}.done`);
  }
  if (keys.length === 0) {
    throw new Error(`mock-ipc: contextual TOUR_VERSION map parsed empty in ${p}.`);
  }
  return keys;
}

const TOUR_VERSION = resolveTourVersion();
const CONTEXTUAL_TOUR_KEYS = resolveContextualTourKeys();

// Minimal inline shapes mirroring src/lib/ipc/bindings.ts.
// We re-declare them here because tests-e2e/ is outside the SvelteKit
// tsconfig include glob; importing from $lib would require path-alias
// plumbing that Playwright's tsconfig does not have. (Type-only imports via
// a RELATIVE path into src/lib/ipc/bindings.ts are fine — no alias involved,
// erased at transpile time — which is why `servers` below uses the real
// generated type instead of a mirror.)

export type MockAccount = {
  id: string;
  name: string;
  uuid: string;
  expires_at: number | null;
};

export type MockInstance = {
  id: string;
  name: string;
  mc_version: string;
  loader: 'vanilla' | 'fabric' | 'quilt' | 'forge' | 'neoforge';
  loader_version: string | null;
  max_heap_mb: number;
  extra_jvm_args: string;
  created_unix_ms: number | null;
  ready: boolean;
  mrpack_name: string | null;
  mrpack_version: string | null;
  mrpack_project_id: string | null;
  mrpack_source: 'modrinth' | 'curseforge' | null;
  mrpack_summary: string | null;
  mrpack_version_id: string | null;
};

// A mod search hit (ModSummary subset the browse cards read).
export type MockModSummary = {
  source: 'modrinth' | 'curseforge';
  project_id: string;
  slug: string | null;
  name: string;
  summary: string;
  icon_url: string | null;
  downloads: number | null;
  author: string;
  updated_at: string | null;
};

// An installed-mod row (InstalledMod subset). mods_install_with_deps appends
// one here so a later mods_list_installed flips the browse card to "Installed".
export type MockInstalledMod = {
  filename: string;
  sha1: string;
  source: 'modrinth' | 'curseforge' | null;
  project_id: string | null;
  version_id: string | null;
  name: string;
  version_number: string | null;
  installed_at: number;
  enabled: boolean;
  requires: string[];
  enrich_attempted: boolean;
};

export type MockState = {
  /** Stored accounts; defaults to empty. */
  accounts?: MockAccount[];
  /** Id of the currently-active account; defaults to null. */
  active_account_id?: string | null;
  /** Stored instances; defaults to empty. */
  instances?: MockInstance[];
  /** Id of the currently-active instance; defaults to null. */
  active_instance_id?: string | null;
  /** Simulated running process; defaults to null. */
  running?: { pid: number; version_id: string } | null;
  /** Whether an install is in progress; defaults to false. */
  installing?: boolean;
  /** Override for app_settings_get.general.theme; defaults to 'system'. */
  theme?: 'system' | 'light' | 'dark';
  /** Hits returned by mods_search; defaults to empty. */
  mod_hits?: MockModSummary[];
  /**
   * Installed mods returned by mods_list_installed. Seeded empty and APPENDED
   * to by mods_install_with_deps so the browse flow's post-install refresh sees
   * the new install. Defaults to empty.
   */
  installed_mods?: MockInstalledMod[];
  /** Servers returned by server_list; defaults to empty. */
  servers?: ServerWithStatus_Serialize[];
  /** get_data_location result (Settings → Storage). `default_dir` and `relocation` are filled in
   *  by the handler when a spec leaves them out. A spec that sets a `restart_required`
   *  relocation must give the FULL generated shape, including `old_root_is_default` and
   *  `retry_possible` — the final dialog reads both. */
  data_location?: {
    effective: string;
    configured: string | null;
    fell_back: boolean;
    default_dir?: string;
    relocation?: unknown;
  };
  /** update_check result overrides; the default is "up to date" with no installer. */
  update_info?: Record<string, unknown>;
  /** plugin:dialog|open result (the OS directory picker). null = cancelled. */
  picked_directory?: string | null;
  /** plan_data_location_change result; null = command unused by the spec. A `migrate` plan gets
   *  `required_bytes` / `free_bytes` from the handler when it leaves them out. */
  data_location_plan?: {
    kind: 'adopt' | 'migrate' | 'already_current';
    path: string;
    required_bytes?: number;
    free_bytes?: number | null;
  } | null;
  /** restart_blocked answer. The move buttons are enabled only on an exact 'none'. */
  restart_block?: 'none' | 'running' | 'busy' | 'unknown';
  /**
   * `scan_instance_mod_compat` result — the shared offline compat scan
   * (ModLocalCompat[]). An entry with `platform_mismatch: true` makes the
   * Installed tab count that mod incompatible, which is what surfaces the
   * panel's "Fix incompatible (N)" migration button. Defaults to empty.
   */
  compat_scan?: unknown[];
  /**
   * `mods_plan_mc_migration` result (McMigrationPlan). Defaults to an
   * all-empty plan so the dialog mounts without throwing. Provide one with
   * replaceable / new_dependencies / stranded rows to drive the migration UI.
   */
  migration_plan?: unknown;
  /** `mods_apply_mc_migration` result (McMigrationReport). Defaults to no outcomes. */
  migration_report?: unknown;
  /**
   * Contextual tours (ids of the contextual-tours `TOUR_VERSION` map, e.g. `'addons'`) left
   * un-seeded, so they fire on their surface as on a first visit. Every other contextual tour is
   * marked done. Defaults to none.
   */
  pending_tours?: string[];
  /**
   * `list_versions` result (VersionEntry[]) — the Minecraft versions the version fields list.
   * Defaults to empty.
   */
  versions?: unknown[];
};

/**
 * Build a MockInstance with sensible defaults, overriding only the fields a
 * test cares about. Centralising the default shape here means a new REQUIRED
 * field on MockInstance is added in ONE place — callers that don't care about
 * it don't need editing, instead of hand-patching every literal across the
 * spec suite.
 *
 * Defaults describe a ready vanilla instance with no modpack provenance.
 */
export function makeInstance(overrides: Partial<MockInstance> = {}): MockInstance {
  return {
    id: 'inst-1',
    name: 'Test Instance',
    mc_version: '1.20.4',
    loader: 'vanilla',
    loader_version: null,
    max_heap_mb: 2048,
    extra_jvm_args: '',
    created_unix_ms: null,
    ready: true,
    mrpack_name: null,
    mrpack_version: null,
    mrpack_project_id: null,
    mrpack_source: null,
    mrpack_summary: null,
    mrpack_version_id: null,
    ...overrides,
  };
}

/**
 * Build a MockInstalledMod with sensible defaults, overriding only the fields a
 * test cares about. Same rationale as makeInstance: a new REQUIRED field lands
 * in one place instead of forcing edits across every installed-mod literal.
 *
 * Defaults describe an enabled Modrinth mod with no dependencies.
 */
export function makeInstalledMod(overrides: Partial<MockInstalledMod> = {}): MockInstalledMod {
  return {
    filename: 'mod.jar',
    sha1: 'sha-mod',
    source: 'modrinth',
    project_id: 'mod',
    version_id: 'mod-v1',
    name: 'Test Mod',
    version_number: '1.0.0',
    installed_at: 0,
    enabled: true,
    requires: [],
    enrich_attempted: false,
    ...overrides,
  };
}

/**
 * Install a fake window.__TAURI_INTERNALS__ via page.addInitScript so that
 * the launcher SvelteKit app can mount in plain Chromium without a Rust
 * backend.  Call this before page.goto() / page.setContent().
 */
export async function installMockIpc(page: Page, state: MockState = {}): Promise<void> {
  // The init script runs in the browser, where the Node-side TOUR_VERSION const
  // is out of scope — so pass it through as serialized data alongside the state.
  await page.addInitScript(
    (arg: { state: MockState; tourVersion: string; contextualTourKeys: string[] }) => {
      const s = arg.state;
      const tourVersion = arg.tourVersion;
      // Suppress every per-surface contextual tour so its popover never sits
      // over a control a spec is clicking — except the ones a spec asks to see
      // (`pending_tours`). Runs before the app mounts.
      const pending = s.pending_tours ?? [];
      try {
        for (const k of arg.contextualTourKeys) {
          if (pending.some((id) => k.startsWith(`ftl.tour.${id}.`))) continue;
          localStorage.setItem(k, '1');
        }
      } catch {
        /* localStorage unavailable (private mode) — acceptable, tours are non-blocking */
      }
      // Defaults — callers only need to supply the fields relevant to
      // the surface under test.
      const defaults: Required<MockState> = {
        accounts: [],
        active_account_id: null,
        instances: [],
        active_instance_id: null,
        running: null,
        installing: false,
        theme: 'system',
        mod_hits: [],
        installed_mods: [],
        servers: [],
        data_location: { effective: 'C:\\Default\\Data', configured: null, fell_back: false },
        picked_directory: null,
        data_location_plan: null,
        restart_block: 'none',
        compat_scan: [],
        migration_plan: {
          fits: [],
          replaceable: [],
          new_dependencies: [],
          stranded: [],
          no_platform_build: [],
          unjudged: [],
        },
        migration_report: { outcomes: [] },
        pending_tours: [],
        versions: [],
      };
      const m = { ...defaults, ...s };
      // Fields the UI patched through app_settings_patch_general; served back by app_settings_get.
      const patchedGeneral: Record<string, unknown> = {};

      // -------------------------------------------------------------------------
      // Command handlers — keyed by the raw snake_case name that tauri-specta
      // passes to __TAURI_INTERNALS__.invoke().
      // -------------------------------------------------------------------------
      type Handler = (args: Record<string, unknown>) => unknown;

      const handlers: Record<string, Handler> = {
        // Accounts
        list_accounts: () => m.accounts,
        get_active_account: () =>
          m.accounts.find((a: { id: string }) => a.id === m.active_account_id) ?? null,

        // Instances
        list_instances: () => m.instances,
        get_active_instance: () =>
          m.instances.find((i: { id: string }) => i.id === m.active_instance_id) ?? null,
        // Heap-slider bounds (the Settings tab's memory slider renders from them) —
        // the backend's policy on a 16 GB machine (src-tauri/src/instances/memory.rs).
        instance_memory_bounds: () => ({
          min_mb: 1024,
          max_mb: 16384,
          default_mb: 6144,
          recommended_max_mb: 12288,
          step_mb: 256,
          ram_known: true,
        }),

        // Servers — the Servers-mode panel's list. The page boots the servers
        // store on mount (serverState.init() + refresh()), so EVERY full-app
        // spec hits server_list — a missing/wrong handler here breaks the
        // whole e2e suite, not just servers-mode specs.
        server_list: () => m.servers,

        // Server diagnosis — selecting a server triggers a diagnose refresh,
        // which stores the result in the server store's diagnoses Map. The
        // __default null fallback would plant a type-violating null there in
        // every servers spec, so return a well-typed empty ServerDiagnosis
        // (mirrors src/lib/ipc/bindings.ts) meaning "nothing to report".
        server_diagnose: () => ({
          status: 'none',
          diagnosis: null,
          client_mods: [],
          forge_skip_count: null,
          log_signature: null,
          server_repair: null,
          port_in_use: null,
          orphan_pid: null,
          corrupt_jar: null,
          suggested_heap_mb: null,
          conflict_mods: [],
          suggested_port: null,
          exit_code: null,
        }),

        // App settings — returns a minimal AppFile_Serialize shape.
        // tour_completed_version MUST equal the app's TOUR_VERSION constant
        // (src/lib/onboarding/state.svelte.ts) so the first-run onboarding
        // tour is treated as already completed and never auto-fires. The
        // tour overlay disables pointer-events on the whole UI beneath it,
        // which breaks any click-driven interaction in tests. A non-matching
        // sentinel (e.g. 'skip') leaves the tour ACTIVE. The value is derived
        // from the app's TOUR_VERSION source (see resolveTourVersion above) and
        // passed in as `tourVersion`, so a version bump can never silently
        // desync the mock.
        app_settings_get: () => ({
          version: 1,
          active_instance: m.active_instance_id,
          onboarding: { tour_completed_version: tourVersion },
          general: { hide_to_tray_during_game: false, game_start_window: 'keep', theme: m.theme, ...patchedGeneral },
        }),

        // Version manifest — `versions` (empty by default); UI guards on versionsError.
        list_versions: () => m.versions,

        // Per-instance commands that fire immediately on instance switch.
        // Reflects installs recorded by mods_install_with_deps (defaults []).
        mods_list_installed: () => m.installed_mods,
        modpack_status: () => null,
        // The Overview's translation row: the instance's coverage, and whether
        // its pack is applied. Nothing installed ships translations — the
        // backend reports a full 100% of nothing (l10n/coverage.rs) and no target.
        // The language comes back resolved as default_target_code (same file)
        // resolves it: a bare launcher locale becomes a Minecraft code.
        l10n_coverage: (args) => {
          const asked = ((args as { lang?: string } | undefined)?.lang ?? '')
            .toLowerCase()
            .replaceAll('-', '_');
          const named: Record<string, string> = { '': 'en_us', en: 'en_us', ru: 'ru_ru' };
          const lang = asked.includes('_') ? asked : (named[asked] ?? `${asked}_${asked}`);
          return {
            lang,
            percent: 100,
            namespaces: [],
            availableCodes: [lang],
            applyGate: 'ready',
            packState: 'not_applied',
          };
        },
        l10n_apply_targets: () => [],

        // Mod-compatibility scan + MC-version migration. The scan feeds the
        // Installed tab's incompatible count (and thus the panel's "Fix
        // incompatible (N)" button); the plan/apply drive the migration dialog. Apply's
        // args land in __mockIpcCalls so a spec can assert the settled payload.
        scan_instance_mod_compat: () => m.compat_scan,
        mods_plan_mc_migration: () => m.migration_plan,
        mods_apply_mc_migration: () => m.migration_report,

        // Mod browser — search + dependency-free fast-path install. Lets an e2e
        // drive the "find a mod → install it → card shows Installed" core flow.
        mods_search: () => ({ hits: m.mod_hits, total: m.mod_hits.length }),
        // A card "Install" (no pinned version) first fetches the project's
        // versions and installs the newest. Return one fabric-compatible version
        // per requested project so the fast-path (no deps, no loader mismatch)
        // applies.
        mods_versions: (args) => {
          const a = args as { source?: 'modrinth' | 'curseforge'; projectId?: string };
          const pid = a.projectId ?? 'mod';
          return [
            {
              source: a.source ?? 'modrinth',
              project_id: pid,
              version_id: `${pid}-v1`,
              name: `${pid} 1.0.0`,
              version_number: '1.0.0',
              game_versions: ['1.20.4'],
              loaders: ['fabric'],
              primary_file: { filename: `${pid}.jar`, url: '', sha1: '', size: 0 },
              dependencies: [],
            },
          ];
        },
        // Modpacks modal — the browse view asks the active source what it can do.
        // Each source's `caps()` (the same table ModpackBrowseView pre-sets from):
        // only CurseForge needs a key; Modrinth and CurseForge filter server-side
        // and export; FTB, ATLauncher and the unsupported rest do neither.
        modpack_source_caps: (args) => {
          const source = (args as { source?: string } | undefined)?.source;
          const remote = source === 'modrinth' || source === 'curseforge';
          return {
            needs_api_key: source === 'curseforge',
            supports_server_filter: remote,
            can_export: remote,
          };
        },
        mods_resolve_install_plan: () => ({
          required: [],
          optional: [],
          incompatible: [],
          unresolvable: [],
          loader_requirements: [],
        }),
        mods_install_with_deps: (args) => {
          const primary = (args?.primary ?? {}) as {
            source?: 'modrinth' | 'curseforge';
            project_id?: string;
            version_id?: string;
          };
          const hit = m.mod_hits.find(
            (h) => h.source === primary.source && h.project_id === primary.project_id,
          );
          const name = hit?.name ?? 'Installed mod';
          m.installed_mods.push({
            filename: `${primary.project_id ?? 'mod'}.jar`,
            sha1: `sha-${primary.project_id ?? 'mod'}`,
            source: primary.source ?? null,
            project_id: primary.project_id ?? null,
            version_id: primary.version_id ?? null,
            name,
            version_number: '1.0.0',
            installed_at: 0,
            enabled: true,
            requires: [],
            enrich_attempted: false,
          });
          return { primary_name: name, installed_dependencies: [] };
        },
        // Single-project lookup (detail modal / drawer flows).
        mods_project: (args) => ({
          summary: {
            name: `Project ${(args as { project_id?: string })?.project_id ?? ''}`,
            slug: null,
          },
        }),
        // Batched display-name lookup — refreshInstalled() resolves names for
        // the installed-badge match through this (grouped by source).
        mods_projects: (args) => {
          const a = args as { source?: string; projectIds?: string[]; project_ids?: string[] };
          const ids = a.projectIds ?? a.project_ids ?? [];
          return ids.map((id) => ({
            source: a.source ?? 'modrinth',
            project_id: id,
            slug: null,
            name: `Project ${id}`,
            summary: '',
            icon_url: null,
            downloads: 0,
            author: '',
            updated_at: null,
          }));
        },
        // The Security section of the Settings tab: offered, and off. The
        // catch-all null would read as an ok-null answer and throw there.
        file_access_info: () => ({
          supported: true,
          folders: null,
          embeddium_misses_nvidia: false,
        }),
        get_playtime: () => ({
          total_seconds: 0,
          session_count: 0,
          last_session_seconds: 0,
          last_session_unix_ms: null,
        }),

        // CurseForge key status — reported as missing so the key banner
        // appears predictably in Settings tests.
        mods_get_curseforge_key_status: () => 'missing',

        // Mod cache size (Settings panel).
        mods_cache_size_bytes: () => 0,

        // Mod updates: never checked, nothing held. The holds need their own
        // empty list — the catch-all null would read as an ok-null list.
        mods_last_update_check: () => null,
        mods_list_holds: () => [],

        // Data-root location (Settings → Storage). `open` is the
        // plugin:dialog|open directory picker — the prefix stripper below
        // reduces it to its bare name.
        get_data_location: () => ({
          default_dir: 'C:\\Default\\Data',
          relocation: { kind: 'idle' },
          fallback: null,
          ...m.data_location,
        }),
        data_root_size_bytes: () => 4096,
        restart_blocked: () => m.restart_block,
        // Settings → Updates. The check answers "up to date" unless a spec says otherwise; the
        // install is never reached in e2e (a real one exits the app).
        update_check: () => ({
          available: false,
          current: '0.0.0',
          latest: '0.0.0',
          release_url: null,
          installer: null,
          sha256sums: null,
          cosign_bundle: null,
          ...m.update_info,
        }),
        update_install: () => null,
        plan_data_location_change: () =>
          m.data_location_plan?.kind === 'migrate'
            ? { required_bytes: 4096, free_bytes: 64 * 1024 ** 3, ...m.data_location_plan }
            : m.data_location_plan,
        plan_data_location_reset: () => ({
          path: 'C:\\Default\\Data',
          pointer_only: false,
          required_bytes: 4096,
          free_bytes: 64 * 1024 ** 3,
          blocking_entries: [],
        }),
        adopt_data_location: () => null,
        // A clean move never returns — the backend restarts the app. Resolving `null` here would
        // make the UI throw on `data.kind`.
        set_data_location: () => new Promise(() => {}),
        cancel_data_location_move: () => null,
        open_data_move_leftovers: () => null,
        open: () => m.picked_directory,

        // Log files / diagnoser — return empty/null so the Logs popover
        // mounts without errors.
        list_log_files: () => [],
        diagnose_log: () => null,
        latest_crash: () => null,

        // Worlds (Worlds tab).
        list_worlds: () => [],

        // Onboarding — mark as completed so tours don't overlay snapshots.
        app_settings_mark_tour_completed: () => null,
        // The patch merges into the same block app_settings_get serves and
        // returns it, as the backend does — a null here would make the UI's
        // confirmed block null.
        app_settings_patch_general: (args) => {
          const patch = (args as { patch?: Record<string, unknown> } | undefined)?.patch ?? {};
          Object.assign(patchedGeneral, patch);
          return { hide_to_tray_during_game: false, game_start_window: 'keep', theme: m.theme, ...patchedGeneral };
        },

        // Default catch-all — any unknown command returns null.
        __default: () => null,
      };

      // -------------------------------------------------------------------------
      // Event system stub — @tauri-apps/api/event calls
      // `invoke('plugin:event|listen', ...)` and uses `transformCallback` to
      // register a numeric handler id.  We return a stable id of 0 and expose
      // `transformCallback` as a no-op so the module initialises cleanly.
      // listen() resolves to an unlisten no-op so the app can call it safely.
      // -------------------------------------------------------------------------
      (window as Window & { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
        // The window and webview the page runs in, which Tauri injects. getCurrentWindow()
        // and getCurrentWebview() read it; without it the app's onMount that starts the
        // window's file-drop listener threw on every boot, and Svelte skipped the effects
        // queued after it — TooltipLayer's measure step among them. Shaped as
        // @tauri-apps/api/mocks' mockWindows('main') sets it; "main" is the label
        // src-tauri/src/lib.rs gives the window.
        metadata: {
          currentWindow: { label: 'main' },
          currentWebview: { windowLabel: 'main', label: 'main' },
        },

        invoke: async (cmdName: string, _args?: unknown): Promise<unknown> => {
          // Strip the "plugin:event|" prefix used by the event system, or
          // any other "plugin:X|" prefix that Tauri 2 plugins use.
          const key = cmdName.includes('|') ? (cmdName.split('|').pop() ?? cmdName) : cmdName;

          if (key === 'listen' || key === 'unlisten') {
            // Event system IPC — return a no-op unlisten token.
            return 0;
          }

          // Per-page call log so specs can assert which commands fired with
          // which args (e.g. an adopt commit must never reach the migrate
          // command). Event-system noise is excluded by the early return.
          const w = window as Window & {
            __mockIpcCalls?: Array<{ cmd: string; args: unknown }>;
          };
          (w.__mockIpcCalls ??= []).push({ cmd: key, args: _args });

          const handler: Handler =
            (handlers[key] as Handler | undefined) ?? (handlers.__default as Handler);
          return handler(_args as Record<string, unknown>);
        },

        // transformCallback is used by @tauri-apps/api to register JS
        // callbacks that the Rust side calls.  In tests we never fire
        // events from Rust, so a counter returning unique ids is sufficient.
        transformCallback: (() => {
          let nextId = 1;
          return (_cb: unknown, _once: boolean): number => nextId++;
        })(),
      };

      // The event plugin's own internals: an unlisten() calls their
      // unregisterListener before it invokes, so without them every listener's
      // teardown (a drawer closing, the page unmounting) threw — an unhandled
      // rejection, a page error. Set as @tauri-apps/api/mocks' mockIPC sets it.
      Object.assign(window, {
        __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
      });
    },
    { state, tourVersion: TOUR_VERSION, contextualTourKeys: CONTEXTUAL_TOUR_KEYS },
  );
}
