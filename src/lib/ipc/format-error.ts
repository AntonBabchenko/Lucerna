import { get } from 'svelte/store';
import { offlineNameRejectionKey } from '$lib/accounts/offline-name';
import { formatSize } from '$lib/format/size';
import { t } from '$lib/i18n';
import type { TranslationKey } from '$lib/i18n/keys.generated';
import { displayLoader } from '$lib/instances/loader-display';
import { failureDetail, failureWhat } from '$lib/instances/settings/settings-sync-view';
import { refusalText } from '$lib/instances/transfer/transfer-view';
import type {
  BundleError,
  DatapackRejection,
  FolderProblem,
  FolderRefusal,
  FormatError,
  Error as IpcError,
  IsolationProblem,
  JavaOrigin,
  JavaUnusableReason,
  JreUnavailableReason,
  LoaderKind,
  MigrationRole,
} from '$lib/ipc/bindings';
import { networkFailureMessage } from '$lib/ipc/network-failure';
import { describeProviderFailure } from '$lib/l10n/provider-failure';
import { describeThemeProblem } from '$lib/theme/problem';

// Detail-bearing errors are truncated to this many code points in the UI; the
// full text lives in the launcher log. Slicing is by code point (spread), not
// UTF-16 unit, so a surrogate pair at the boundary is never split.
const DETAIL_TRUNCATE_CODE_POINTS = 120;

// Stable channel ids from `network::consent::ConsentedChannel::id()` mapped to
// the display name of the setting that turns them on. An unknown id (a newer
// backend against an older UI) falls back to a generic phrase rather than
// printing a raw identifier at the user.
const CONSENTED_CHANNEL_LABELS: Record<string, TranslationKey> = {
  server_ping: 'settings.general.serverPing.label',
  ai_translation: 'settings.aiTranslation.label',
};

/**
 * Render an Opaque error's `headline` plus its raw `detail`:
 *   - no detail            → `headline`
 *   - detail ≤ 120 cp      → `headline: detail`
 *   - detail >  120 cp     → `headline: <first 120>… (open Logs for full text)`
 *
 * Single source of truth for the "human sentence + truncated detail + point at
 * Logs" convention. Every Opaque variant in formatError routes through here so
 * the formatting is identical everywhere (generalises the old inline `io` case).
 */
function keyringHeadlineKey(op: 'read' | 'write' | 'delete'): TranslationKey {
  switch (op) {
    case 'read':
      return 'errors.keyring.read';
    case 'write':
      return 'errors.keyring.write';
    case 'delete':
      return 'errors.keyring.delete';
    default: {
      const _exhaustive: never = op;
      return _exhaustive;
    }
  }
}

export function withDetailTail(headline: string, raw: string | null | undefined): string {
  if (!raw) return headline;
  const codePoints = [...raw];
  if (codePoints.length <= DETAIL_TRUNCATE_CODE_POINTS) {
    return `${headline}: ${raw}`;
  }
  const hint = get(t)('errors.ioTruncatedHint');
  return `${headline}: ${codePoints.slice(0, DETAIL_TRUNCATE_CODE_POINTS).join('')}… (${hint})`;
}

/** A headline followed by the typed error that caused it, both in the user's
 *  language: the cause is formatted by its own rules (an opaque cause keeps its
 *  truncated tail). Two sentences, since the cause is a whole message. */
function withCause(headline: string, cause: IpcError): string {
  return `${headline}. ${formatError(cause)}`;
}

/** A platform tag list inside a sentence. An empty list reads as an em dash,
 *  never as a gap — CurseForge files may carry no loader tag at all. */
function listOrDash(items: string[]): string {
  return items.length > 0 ? items.join(', ') : '—';
}

export type ErrorClass = 'clean' | 'transport' | 'opaque';

/**
 * The display-policy registry. Every Error variant is assigned exactly one
 * class; the `Record<IpcError['kind'], …>` type makes a missing assignment a
 * compile error, so a new variant in bindings.ts cannot land unclassified. The
 * vitest sweep enforces the per-class invariants at runtime (transport hides
 * url/detail; opaque truncates + points at Logs). Together they keep every
 * error rendered consistently.
 *
 *   clean     — message fully built from structured fields (the default).
 *   transport — network/availability; clean actionable, no raw detail.
 *   opaque    — parse/io/spawn; headline + truncated detail + "open Logs".
 */
export const ERROR_CLASS: Record<IpcError['kind'], ErrorClass> = {
  // Transport — clean actionable, detail to log only.
  network: 'transport',
  mods_network: 'transport',
  mods_platform_unreachable: 'transport',
  // Opaque — headline + truncated detail + "open Logs".
  io: 'opaque',
  keyring: 'opaque',
  java_spawn: 'opaque',
  auth_failed: 'opaque',
  forge_maven_metadata_parse_failed: 'opaque',
  forge_installer_corrupted: 'opaque',
  // Built from the version pair only — nothing to truncate.
  forge_installer_unverifiable: 'clean',
  forge_patcher_failed: 'opaque',
  forge_processor_output_mismatch: 'opaque',
  mods_decode: 'opaque',
  mods_cache_io: 'opaque',
  mods_instance_path: 'opaque',
  mod_group_name_invalid: 'clean',
  mod_group_not_found: 'clean',
  mod_group_mod_gone: 'clean',
  mod_groups_unusable: 'opaque',
  // Built from the link's path, its target and its kind: no raw tail.
  link_target_missing: 'clean',
  bisect_program_open: 'clean',
  bisect_nothing_to_do: 'clean',
  bisect_game_running: 'clean',
  bisect_ask_game_closed: 'clean',
  bisect_instance_changed: 'clean',
  bisect_unreadable: 'clean',
  bisect_no_space: 'clean',
  modpack_invalid_archive: 'opaque',
  friend_file_invalid: 'opaque',
  friend_file_too_new: 'clean',
  friend_file_changed: 'clean',
  friend_name_taken: 'clean',
  friend_file_part_too_big: 'clean',
  friend_file_too_big: 'clean',
  friend_folder_linked: 'clean',
  modpack_manifest_invalid: 'opaque',
  modpack_instance_creation_failed: 'opaque',
  // Names the unfinished profile and its folder; the import's own failure is the tail.
  modpack_import_leftover: 'opaque',
  modpack_export_failed: 'opaque',
  backup_corrupt: 'opaque',
  world_import_invalid_archive: 'opaque',
  playtime_io: 'opaque',
  tray_io: 'opaque',
  window_io: 'opaque',
  update_check_failed: 'opaque',
  update_verification_failed: 'opaque',
  update_install_failed: 'opaque',
  import_instance_unreadable: 'opaque',
  server_spawn_failed: 'opaque',
  server_installer_failed: 'opaque',
  sftp_connect_failed: 'opaque',
  sftp_transfer_failed: 'opaque',
  mc_logs_upload: 'opaque',
  server_import_invalid_archive: 'opaque',
  servers_dat_parse: 'opaque',
  level_dat_parse: 'opaque',
  cosmetic_image_invalid: 'opaque',
  skin_library: 'opaque',
  // Clean — everything else (self-contained from structured fields).
  server_loader_ambiguous: 'clean',
  host_not_allowed: 'clean',
  consented_channel_disabled: 'clean',
  hash_mismatch: 'clean',
  already_running: 'clean',
  account_not_set: 'clean',
  instance_busy: 'clean',
  // A headline and a typed cause, which carries its own class.
  modpack_update_rolled_back: 'clean',
  content_update_rollback_incomplete: 'clean',
  content_update_unfinished: 'clean',
  auth_cancelled: 'clean',
  microsoft_sign_in_expired: 'clean',
  no_minecraft_profile: 'clean',
  auth_pending_approval: 'clean',
  unknown_version: 'clean',
  unsupported_platform: 'clean',
  loader_unavailable: 'clean',
  loader_builds_not_offered: 'clean',
  loader_versions_unreadable: 'clean',
  last_instance: 'clean',
  no_version_selected: 'clean',
  instance_not_found: 'clean',
  forge_promotions_unavailable: 'clean',
  forge_no_build_for: 'clean',
  forge_unsupported_processor: 'clean',
  forge_mappings_missing: 'clean',
  instance_name_empty: 'clean',
  instance_name_too_long: 'clean',
  instance_dir_name_empty: 'clean',
  instance_dir_name_taken: 'clean',
  instance_dir_name_reserved: 'clean',
  instance_dir_locked: 'clean',
  path_not_launchable: 'clean',
  mods_platform_auth: 'clean',
  mods_distribution_disabled: 'clean',
  mods_not_found: 'clean',
  server_match_stale: 'clean',
  mod_version_not_for_instance: 'clean',
  mods_platform_unsupported: 'clean',
  changelog_unsupported: 'clean',
  mods_sha1_unavailable: 'clean',
  mods_sha1_mismatch: 'clean',
  mods_dependency_unresolvable: 'clean',
  mods_filename_conflict: 'clean',
  // Built from the installed row's display name — nothing to truncate.
  mods_already_installed: 'clean',
  mods_unsafe_filename: 'clean',
  modpack_format_unknown: 'clean',
  // Import-by-link: both carry a self-contained, user-facing reason built in
  // Rust from the link itself — nothing to truncate or hide.
  import_url_invalid: 'clean',
  import_url_unsupported_source: 'clean',
  modpack_unsupported_manifest_version: 'clean',
  modpack_unsupported_loader: 'clean',
  modpack_download_host_not_allowed: 'clean',
  modpack_sha1_unavailable: 'clean',
  modpack_mod_distribution_disabled: 'clean',
  modpack_overrides_path_escape: 'clean',
  // A pack folder entry that is a link: names it and says where to remove it.
  addon_entry_is_link: 'clean',
  modpack_overrides_too_large: 'clean',
  modpack_no_files_selected: 'clean',
  modpack_partial_failure: 'clean',
  modpack_bundled_no_url: 'clean',
  modpack_cf_distribution_disabled: 'clean',
  manual_downloads_folder_unreadable: 'opaque',
  world_not_found: 'clean',
  world_in_use: 'clean',
  world_level_dat_missing: 'clean',
  world_level_dat_only_old: 'clean',
  world_path_invalid: 'clean',
  world_name_unresolvable: 'clean',
  // `clean`, not `opaque`: the whole value of this variant is a fully
  // translated sentence carrying both fields. An opaque rendering would
  // truncate a raw English tail, which is what choosing a typed variant over
  // `io` was meant to avoid.
  world_restore_stranded: 'clean',
  world_recover_target_occupied: 'clean',
  screenshot_not_found: 'clean',
  screenshot_path_invalid: 'clean',
  backup_not_found: 'clean',
  world_import_not_a_world: 'clean',
  world_import_unsupported_source: 'clean',
  world_import_too_large: 'clean',
  world_import_partial_left: 'clean',
  // Both built entirely from structured fields — a folder NAME plus an
  // instance display NAME; a name plus a typed role rendered through
  // `migrationRoleKey` — so there is nothing raw to truncate: `clean`.
  world_migrate_partial_left: 'clean',
  world_migrate_instance_running: 'clean',
  // Built from structured fields only (names, a typed role or refusal, a typed
  // cause formatted on its own, a folder path): `clean`.
  transfer_instance_busy: 'clean',
  transfer_invalid_selection: 'clean',
  transfer_refused: 'clean',
  transfer_failed: 'clean',
  transfer_rollback_incomplete: 'clean',
  // Says which rule the file broke; only an I/O detail is raw, and it is truncated.
  theme_invalid: 'clean',
  theme_not_found: 'clean',
  settings_sync_failed: 'clean',
  settings_sync_file: 'clean',
  settings_sync_game_running: 'clean',
  settings_sync_ask_game_closed: 'clean',
  quick_play_address_invalid: 'clean',
  import_unsupported_loader: 'clean',
  import_source_unrecognized: 'clean',
  import_no_provenance: 'clean',
  import_source_missing: 'clean',
  saved_server_name_invalid: 'clean',
  offline_name_invalid: 'clean',
  saved_server_list_changed: 'clean',
  server_invalid_property: 'clean',
  server_eula_not_accepted: 'clean',
  server_jar_unavailable: 'clean',
  server_already_running: 'clean',
  server_upload_in_progress: 'clean',
  server_maintenance_in_progress: 'clean',
  server_content_busy: 'clean',
  server_tree_busy: 'clean',
  upload_cancelled: 'clean',
  server_not_running: 'clean',
  server_mod_required_by_other: 'clean',
  server_file_invalid: 'clean',
  server_core_unsupported: 'clean',
  server_content_stale: 'clean',
  server_world_not_created: 'clean',
  server_world_only_old: 'clean',
  server_name_invalid: 'clean',
  upload_not_configured: 'clean',
  sftp_auth_failed: 'clean',
  sftp_host_key_mismatch: 'clean',
  server_import_unsupported_source: 'clean',
  server_import_too_large: 'clean',
  server_import_not_a_server: 'clean',
  server_import_staging_expired: 'clean',
  mc_version_required: 'clean',
  mc_version_unlisted: 'clean',
  mc_version_unchecked: 'clean',
  server_saved_mc_version_missing: 'clean',
  server_saved_mc_version_unknown: 'clean',
  data_location_busy: 'clean',
  data_location_invalid: 'clean',
  data_location_migration_failed: 'opaque',
  data_location_unavailable: 'clean',
  data_root_unreachable: 'clean',
  // Built from one boolean — there is no raw text to truncate.
  data_relocation_in_progress: 'clean',
  update_blocked: 'clean',
  // Built entirely from structured fields (filename + typed reason) — see
  // `datapackRejectionKey` below for why the reason is a typed lookup rather
  // than a raw string.
  datapack_invalid: 'clean',
  // Clean: the reason is typed. Its nested `details` (probe output, an OS
  // error) are shown cut to one line by `javaUnusableReasonText`.
  java_unusable: 'clean',
  // Built from the typed reason; the raw cause of two of them is cut to one line.
  isolation: 'clean',
  // Settings could not be read: an io or parse failure, whose raw text is
  // useful only in the log.
  java_settings_unreadable: 'opaque',
  // A component name only.
  managed_java_missing: 'clean',
  client_jar_invalid: 'clean',
  // Clean like `java_unusable`: the reason is typed, and a download's cause
  // is a typed error worded by its own class.
  jre_unavailable: 'clean',
  // Structured fields only (filename + two sizes) — nothing to truncate.
  datapack_too_large: 'clean',
  // Built from the instance's own version string — nothing to truncate.
  datapacks_unsupported_version: 'clean',
  // Two filenames, both ours to show — nothing to truncate.
  datapack_legacy_case_name: 'clean',
  // Vanilla Tweaks builder. The version is ours; the build message is the
  // upstream service's own wording, kept verbatim because we do not know its
  // failure modes and paraphrasing would hide them.
  vanilla_tweaks_unavailable: 'clean',
  vanilla_tweaks_build_failed: 'clean',
  vanilla_tweaks_bundle_too_large: 'clean',
  // In-game mod localization — the override editor. All three are built
  // entirely from structured fields; nothing to truncate or hide.
  l10n_translation_invalid: 'clean',
  l10n_format_unknown: 'clean',
  l10n_format_too_old: 'clean',
  l10n_namespace_invalid: 'clean',
  l10n_lang_invalid: 'clean',
  l10n_prefill_key_missing: 'clean',
  l10n_prefill_busy: 'clean',
  // Translation sharing — export/import of a bundle. All four are built
  // entirely from structured fields (a typed `BundleError` for the rejection,
  // nothing at all for the other three); nothing to truncate or hide.
  l10n_share_bundle_invalid: 'clean',
  l10n_share_prefill_active: 'clean',
  l10n_share_dest_reserved: 'clean',
  l10n_share_nothing_to_export: 'clean',
  // Transport, not opaque: `details` is a provider's raw error body, which can
  // echo the API key we just sent. The transport policy keeps it out of the UI
  // entirely (and the vitest sweep enforces that), while provider + status are
  // still enough to tell a bad key from a rate limit from a wrong model name.
  l10n_prefill_provider: 'transport',
};

/**
 * Map a backend `DataLocationInvalid` reason token (a stable snake_case key —
 * `not_absolute` | `nested` | `same` | `not_empty`) to a translated,
 * human-readable clause. Never echoes the raw token to the user; an
 * unrecognized token falls back to a generic "not a valid location" clause.
 * `contains_links` never reaches this function — formatError gives it a sentence of its own.
 */
function dataLocationInvalidReason(reason: string): string {
  const translate = get(t);
  switch (reason) {
    case 'not_absolute':
      return translate('errors.dataLocationInvalidReason.notAbsolute');
    case 'nested':
      return translate('errors.dataLocationInvalidReason.nested');
    case 'same':
      return translate('errors.dataLocationInvalidReason.same');
    case 'not_empty':
      return translate('errors.dataLocationInvalidReason.notEmpty');
    case 'not_a_data_root':
      return translate('errors.dataLocationInvalidReason.notADataRoot');
    case 'not_writable':
      return translate('errors.dataLocationInvalidReason.notWritable');
    default:
      return translate('errors.dataLocationInvalidReason.unknown');
  }
}

/**
 * `data_location_migration_failed` stays `opaque`: a short headline, the raw `reason` as the
 * truncated tail, then structured sentences. It always means the launcher still runs from the
 * ORIGINAL folder — but only `!restore_incomplete` lets us say that folder is unchanged; when a
 * rollback step failed, "unchanged" would be a lie, so that sentence is swapped out rather than
 * appended to. (Deliberately not `clean` like `world_restore_stranded`: that one has no raw tail.)
 */
function dataLocationMigrationFailed(
  e: Extract<IpcError, { kind: 'data_location_migration_failed' }>,
): string {
  const translate = get(t);
  const head = withDetailTail(translate('errors.dataLocationMigrationFailed'), e.reason);
  const sentences = [
    translate(
      e.restore_incomplete
        ? 'errors.dataLocationRestoreIncomplete'
        : 'errors.dataLocationMigrationUnchanged',
    ),
  ];
  if (e.partial_copy_left) {
    sentences.push(translate('errors.dataLocationPartialCopyLeft', { path: e.partial_copy_left }));
  }
  // A backend reason may already end in a full stop; never render "..".
  return `${head.replace(/[.\s]+$/, '')}. ${sentences.join(' ')}`;
}

/** The first line of a nested detail, cut like `withDetailTail` cuts one. */
function firstLineTruncated(raw: string): string {
  const line = raw.split(/\r?\n/).find((l) => l.trim() !== '') ?? '';
  const codePoints = [...line.trim()];
  return codePoints.length <= DETAIL_TRUNCATE_CODE_POINTS
    ? codePoints.join('')
    : `${codePoints.slice(0, DETAIL_TRUNCATE_CODE_POINTS).join('')}…`;
}

/** Whose Java it was — an instance's own, Settings' row for a major, or a
 *  server's own — so the sentence names the place to change it. */
function javaUnusableKey(origin: JavaOrigin): TranslationKey {
  switch (origin.kind) {
    case 'instance':
      return 'errors.javaUnusable';
    case 'default':
      return 'errors.javaUnusableDefault';
    case 'server':
      return 'errors.javaUnusableServer';
    default: {
      const _exhaustive: never = origin;
      return _exhaustive;
    }
  }
}

/** Why Lucerna's runtime could not be had. Exhaustive like
 *  `javaUnusableReasonText`. */
function jreUnavailableReasonText(reason: JreUnavailableReason): string {
  const translate = get(t);
  switch (reason.kind) {
    case 'download':
      // The failure itself, worded by its own rules: a network failure names
      // the site and the reason, never its English `Display`.
      return formatError(reason.cause);
    case 'unsupported_platform':
      return translate('errors.jreUnavailableReason.unsupportedPlatform', {
        os: reason.os,
        arch: reason.arch,
      });
    case 'unknown_component':
      return translate('errors.jreUnavailableReason.unknownComponent', { id: reason.id });
    default: {
      const _exhaustive: never = reason;
      return _exhaustive;
    }
  }
}

/**
 * Why a chosen Java cannot be used, in the user's language. Exhaustive like
 * `datapackRejectionKey`: a new `JavaUnusableReason` variant fails to compile
 * here instead of rendering nothing. Exported for `JavaPathField`, which shows
 * the same reason under the field. Nested details (probe output, an OS error)
 * are cut to their first line; the launcher log keeps them whole.
 */
export function javaUnusableReasonText(reason: JavaUnusableReason): string {
  const translate = get(t);
  switch (reason.kind) {
    case 'open_to_limited_game':
      return translate('errors.javaUnusableReason.openToLimitedGame');
    case 'file_access_unknown':
      return translate('errors.javaUnusableReason.fileAccessUnknown');
    case 'not_found':
      return translate('errors.javaUnusableReason.notFound');
    case 'unreadable':
      return translate('errors.javaUnusableReason.unreadable', {
        details: firstLineTruncated(reason.details),
      });
    case 'not_java':
      return translate('errors.javaUnusableReason.notJava');
    case 'probe_failed':
      return translate('errors.javaUnusableReason.probeFailed', {
        details: firstLineTruncated(reason.details),
      });
    case 'too_old':
      return translate('errors.javaUnusableReason.tooOld', {
        found: reason.found,
        required: reason.required,
      });
    case 'wrong_arch':
      return translate('errors.javaUnusableReason.wrongArch', {
        found: reason.found,
        expected: reason.expected,
      });
    default: {
      const _exhaustive: never = reason;
      return _exhaustive;
    }
  }
}

/** Why the limit on file access could not be put on, or the game was not
 *  started with it. Exhaustive: a new reason does not compile unworded. */
export function isolationProblemText(problem: IsolationProblem): string {
  const translate = get(t);
  switch (problem.kind) {
    case 'unsupported_os':
      return translate('errors.isolation.unsupportedOs');
    case 'disk_without_rights':
      return translate('errors.isolation.diskWithoutRights', { path: problem.path });
    case 'cannot_apply':
      return withDetailTail(
        translate('errors.isolation.cannotApply', { path: problem.path }),
        problem.details,
      );
    case 'not_effective':
      return translate(
        problem.links ? 'errors.isolation.notEffectiveLinks' : 'errors.isolation.notEffective',
      );
    case 'linked_folder':
      return translate('errors.isolation.linkedFolder', {
        folder: problem.folder,
        target: problem.target,
      });
    case 'mods_linked':
      return translate('errors.isolation.modsLinked', { target: problem.target });
    case 'java_unreadable':
      return translate('errors.isolation.javaUnreadable', { path: problem.path });
    case 'record_unreadable':
      return withDetailTail(
        translate('errors.isolation.recordUnreadable', { path: problem.path }),
        problem.details,
      );
    case 'folder_refused':
      return translate('errors.isolation.folder', {
        path: problem.path,
        reason: translate(FOLDER_REFUSAL[problem.reason]),
      });
    default: {
      const _exhaustive: never = problem;
      return _exhaustive;
    }
  }
}

const FOLDER_REFUSAL: Record<FolderRefusal, TranslationKey> = {
  not_a_folder: 'errors.isolation.folderReason.notAFolder',
  drive_root: 'errors.isolation.folderReason.driveRoot',
  profile: 'errors.isolation.folderReason.profile',
  app_data: 'errors.isolation.folderReason.appData',
  system: 'errors.isolation.folderReason.system',
  launcher_data: 'errors.isolation.folderReason.launcherData',
  contains_protected: 'errors.isolation.folderReason.containsProtected',
  already_listed: 'errors.isolation.folderReason.alreadyListed',
};

/**
 * Map a backend `DatapackRejection` (a typed enum, not a message — see the
 * variant's doc comment in `error.rs`) to its translation key. The switch has
 * no `default` fallthrough: every arm returns directly, so a new
 * `DatapackRejection` variant that isn't handled here falls through to the
 * `_exhaustive: never` assignment below and fails to compile, rather than
 * silently rendering nothing for the new reason.
 *
 * Exported because the same rejection reaches the user down a second path: a
 * migration's `LeftReason::NotADatapack` carries one, and the completion toast
 * says which it was rather than an umbrella "not accepted as a datapack".
 */
export function datapackRejectionKey(reason: DatapackRejection): TranslationKey {
  switch (reason) {
    case 'not_a_zip':
      return 'errors.datapackInvalidReason.notAZip';
    case 'is_a_resource_pack':
      return 'errors.datapackInvalidReason.isAResourcePack';
    case 'not_a_pack':
      return 'errors.datapackInvalidReason.notAPack';
    default: {
      const _exhaustive: never = reason;
      return _exhaustive;
    }
  }
}

/**
 * Map a `MigrationRole` to the dictionary key for its word. The role reaches
 * the user inside a translated sentence ("it is the source of this
 * migration"), so it must be a word in the user's language, never the serde
 * tag. No `default` fallthrough beyond the exhaustiveness guard: a new role
 * that isn't handled here fails to compile rather than rendering nothing.
 */
function migrationRoleKey(role: MigrationRole): TranslationKey {
  switch (role) {
    case 'source':
      return 'worlds.migrate.role.source';
    case 'target':
      return 'worlds.migrate.role.target';
    default: {
      const _exhaustive: never = role;
      return _exhaustive;
    }
  }
}

/**
 * Render a backend `FormatError` (Minecraft's `%s`/`%N$s` grammar rejection —
 * see the variant's doc comment in `l10n/validate.rs`) as a translated
 * clause. Unlike `datapackRejectionKey`, this returns the rendered STRING
 * directly rather than a `TranslationKey`: each variant carries different
 * fields to interpolate (the offending specifier, or the index/available
 * pair), so there is no single flat `values` shape a caller could pass to
 * `translate()` uniformly. The switch has no `default` fallthrough, so a new
 * `FormatError` variant that isn't handled here fails to compile rather than
 * silently rendering nothing.
 */
function formatErrorReason(reason: FormatError): string {
  const translate = get(t);
  switch (reason.kind) {
    case 'unsupported_specifier':
      return translate('errors.l10nTranslationInvalidReason.unsupportedSpecifier', {
        specifier: reason.specifier,
      });
    case 'dangling_percent':
      return translate('errors.l10nTranslationInvalidReason.danglingPercent');
    case 'index_out_of_range':
      return translate('errors.l10nTranslationInvalidReason.indexOutOfRange', {
        index: reason.index,
        available: reason.available,
      });
    default: {
      const _exhaustive: never = reason;
      return _exhaustive;
    }
  }
}

/**
 * Render a backend `BundleError` (why a share bundle was rejected as a whole —
 * see the variant's doc comment in `l10n/share.rs`) as a translated clause.
 * Returns the rendered string rather than a `TranslationKey` for the same
 * reason `formatErrorReason` does: the variants carry different fields to
 * interpolate, so there is no single flat `values` shape a caller could pass
 * uniformly. The switch has no `default` fallthrough, so a new `BundleError`
 * variant that isn't handled here fails to compile rather than silently
 * rendering nothing.
 *
 * `no_metadata` deliberately ignores `looks_like_resource_pack`: the import
 * dialog renders a richer, context-aware hint for that case ("this looks like
 * a regular resource pack — install it as one instead"), and this is the
 * generic fallback used everywhere else, where that advice would not fit.
 */
function bundleErrorReason(reason: BundleError): string {
  const translate = get(t);
  switch (reason.kind) {
    case 'not_a_zip':
      return translate('errors.l10nShareBundleReason.notAZip');
    case 'no_metadata':
      return translate('errors.l10nShareBundleReason.noMetadata');
    case 'metadata_too_large':
      return translate('errors.l10nShareBundleReason.metadataTooLarge');
    case 'schema_invalid':
      return translate('errors.l10nShareBundleReason.schemaInvalid');
    case 'schema_too_new':
      return translate('errors.l10nShareBundleReason.schemaTooNew', { found: reason.found });
    case 'lang_invalid':
      return translate('errors.l10nShareBundleReason.langInvalid', { lang: reason.lang });
    case 'too_many_namespaces':
      return translate('errors.l10nShareBundleReason.tooManyNamespaces');
    case 'too_many_entries':
      return translate('errors.l10nShareBundleReason.tooManyEntries');
    default: {
      const _exhaustive: never = reason;
      return _exhaustive;
    }
  }
}

/** Which way the data folder can't be used, in words: "not there" is never said for
 *  "couldn't check" (then the OS's own words follow). */
function dataRootUnreachable(path: string, problem: FolderProblem): string {
  const translate = get(t);
  switch (problem.kind) {
    case 'missing':
      return translate('errors.dataRootUnreachable.missing', { path });
    case 'not_a_folder':
      return translate('errors.dataRootUnreachable.notAFolder', { path });
    case 'not_a_data_root':
      return translate('errors.dataRootUnreachable.notADataRoot', { path });
    case 'unreadable':
      return translate('errors.dataRootUnreachable.unreadable', { path, details: problem.details });
    case 'timed_out':
      return translate('errors.dataRootUnreachable.timedOut', { path, seconds: problem.seconds });
  }
}

/**
 * Render a typed IPC Error as a human-readable single-line string.
 *
 * Single source of truth for error text shown anywhere in the UI.
 * Context-specific wrappers (the modal's ipcErrorMessage, the picker's
 * formatLoaderError) handle a couple of cases with shorter context-aware
 * wording, then delegate here for everything else — so no JSON.stringify
 * leak for unhandled variants.
 *
 * The switch is exhaustive over every variant of the Error union as of
 * the bindings.ts at this commit. Adding a new variant to error.rs
 * without extending this function would surface as a TypeScript error
 * at the `_exhaustive: never` line, not as a runtime JSON leak.
 */
export function formatError(e: IpcError): string {
  const translate = get(t);
  switch (e.kind) {
    case 'network':
      return networkFailureMessage(e.url, e.failure);
    case 'host_not_allowed':
      return translate('errors.hostNotAllowed', { url: e.url });
    case 'consented_channel_disabled':
      return translate('errors.consentedChannelDisabled', {
        channel: translate(CONSENTED_CHANNEL_LABELS[e.channel] ?? 'errors.consentedChannelGeneric'),
      });
    case 'hash_mismatch':
      return translate('errors.hashMismatch', { path: e.path });
    case 'java_spawn':
      return withDetailTail(translate('errors.javaSpawn'), e.details);
    case 'java_unusable':
      return translate(javaUnusableKey(e.origin), {
        path: e.path,
        major: e.origin.kind === 'default' ? e.origin.major : 0,
        reason: javaUnusableReasonText(e.reason),
      });
    case 'isolation':
      return isolationProblemText(e.problem);
    case 'java_settings_unreadable':
      return withDetailTail(translate('errors.javaSettingsUnreadable'), e.details);
    case 'managed_java_missing':
      return translate('errors.managedJavaMissing');
    case 'client_jar_invalid':
      return translate(e.missing ? 'errors.clientJarMissing' : 'errors.clientJarDamaged', {
        mc: e.mc_version,
      });
    case 'jre_unavailable':
      return translate(
        e.stage === 'game_runtime' ? 'errors.jreUnavailable' : 'errors.jreUnavailableInstaller',
        { major: e.major, reason: jreUnavailableReasonText(e.reason) },
      );
    case 'already_running':
      return translate('errors.alreadyRunning');
    case 'account_not_set':
      return translate('errors.accountNotSet');
    case 'offline_name_invalid':
      return translate('errors.offlineNameInvalid', {
        name: e.name,
        reason: translate(offlineNameRejectionKey(e.reason)),
      });
    case 'instance_busy':
      return translate('errors.instanceBusy');
    case 'auth_cancelled':
      return translate('errors.authCancelled');
    case 'auth_failed':
      return withDetailTail(translate('errors.authFailed', { stage: e.stage }), e.details);
    case 'microsoft_sign_in_expired':
      return translate('errors.microsoftSignInExpired');
    case 'no_minecraft_profile':
      return translate('errors.noMinecraftProfile');
    case 'auth_pending_approval':
      return translate('errors.authPendingApproval');
    case 'cosmetic_image_invalid':
      return withDetailTail(translate('errors.cosmeticImageInvalid'), e.details);
    case 'skin_library':
      return withDetailTail(translate('errors.skinLibrary'), e.details);
    case 'unknown_version':
      return translate('errors.unknownVersion', { id: e.id });
    case 'unsupported_platform':
      return translate('errors.unsupportedPlatform', { os: e.os, arch: e.arch });
    case 'loader_unavailable':
      return translate('errors.loaderUnavailable', {
        loader: displayLoader(e.loader as LoaderKind),
        mcVersion: e.mc_version,
      });
    case 'loader_builds_not_offered':
      return translate('errors.loaderBuildsNotOffered', {
        loader: displayLoader(e.loader as LoaderKind),
        mcVersion: e.mc_version,
      });
    case 'loader_versions_unreadable':
      return translate('errors.loaderVersionsUnreadable', {
        loader: displayLoader(e.loader as LoaderKind),
        mcVersion: e.mc_version,
      });
    case 'last_instance':
      return translate('errors.lastInstance');
    case 'no_version_selected':
      return translate('errors.noVersionSelected');
    case 'instance_not_found':
      return translate('errors.instanceNotFound', { id: e.id });
    case 'io':
      return withDetailTail(translate('errors.io', { path: e.path }), e.details);
    case 'keyring':
      // A headline per operation; the tail is the keyring's own text, which
      // carries the platform error — truncated, with Logs as the way in.
      return withDetailTail(translate(keyringHeadlineKey(e.op)), e.details);
    case 'forge_promotions_unavailable':
      return translate('errors.forgePromotionsUnavailable', { flavor: e.flavor });
    case 'forge_maven_metadata_parse_failed':
      return withDetailTail(translate('errors.forgeMavenMetadataParseFailed'), e.details);
    case 'forge_no_build_for':
      return translate('errors.forgeNoBuildFor', { mc: e.mc });
    case 'forge_installer_unverifiable':
      return translate('errors.forgeInstallerUnverifiable', { mc: e.mc, fv: e.fv });
    case 'forge_installer_corrupted':
      return withDetailTail(
        translate('errors.forgeInstallerCorrupted', { mc: e.mc, fv: e.fv }),
        e.details,
      );
    case 'forge_unsupported_processor':
      return translate('errors.forgeUnsupportedProcessor', { coord: e.coord });
    case 'forge_patcher_failed':
      return withDetailTail(
        translate('errors.forgePatcherFailed', { processor: e.processor }),
        e.details,
      );
    case 'forge_processor_output_mismatch':
      return withDetailTail(
        translate('errors.forgeProcessorOutputMismatch', { processor: e.processor }),
        e.details,
      );
    case 'forge_mappings_missing':
      return translate('errors.forgeMappingsMissing', { mc: e.mc });
    case 'instance_name_empty':
      return translate('errors.instanceNameEmpty');
    case 'instance_name_too_long':
      return translate('errors.instanceNameTooLong', { actual: e.actual, max: e.max });
    case 'instance_dir_name_empty':
      return translate('errors.instanceDirNameEmpty');
    case 'instance_dir_name_taken':
      return translate('errors.instanceDirNameTaken', { name: e.name });
    case 'instance_dir_name_reserved':
      return translate('errors.instanceDirNameReserved', { name: e.name });
    case 'instance_dir_locked':
      return translate('errors.instanceDirLocked', { name: e.name });
    case 'path_not_launchable':
      // Two remedies, two messages: rename the instance folder, or move the
      // data root. Same distinction the Settings tab's folder row draws.
      return e.data_root
        ? translate('errors.pathNotLaunchableDataRoot')
        : translate('errors.pathNotLaunchableInstance');
    case 'mc_logs_upload':
      return withDetailTail(translate('errors.mcLogsUpload'), e.details);
    case 'mods_network':
      return networkFailureMessage(e.url, e.failure);
    case 'mods_platform_auth':
      return e.kind_detail === 'invalid'
        ? translate('errors.modsPlatformAuthInvalid')
        : translate('errors.modsPlatformAuthMissing');
    case 'mods_platform_unreachable':
      return translate('errors.modsPlatformUnreachable');
    case 'mods_distribution_disabled':
      return translate('errors.modsDistributionDisabled', { source: e.source });
    case 'server_match_stale':
      return translate('errors.serverMatchStale');
    case 'mods_not_found':
      return translate('errors.modsNotFound', { source: e.source });
    case 'mod_version_not_for_instance':
      // Normally never shown: the three paths that can install such a build
      // open a confirmation from these same fields instead. This is the text
      // for every OTHER surface the refusal can reach (a repair card, the
      // dependency graph, «Update») — and it is true, unlike «no longer
      // available».
      return translate('errors.modVersionNotForInstance', {
        versionMc: listOrDash(e.version_mc),
        versionLoaders: listOrDash(e.version_loaders.map(displayLoader)),
        instanceMc: e.instance_mc,
        instanceLoader: displayLoader(e.instance_loader),
      });
    case 'mods_platform_unsupported':
      return translate('errors.modsPlatformUnsupported', { source: e.source });
    case 'mods_decode':
      return withDetailTail(translate('errors.modsDecode', { source: e.source }), e.details);
    case 'mods_sha1_unavailable':
      return translate('errors.modsSha1Unavailable');
    case 'mods_sha1_mismatch':
      // Wording intentionally omits the raw hashes — they're noise to a user;
      // the full hex lives in the launcher log.
      return translate('errors.modsSha1Mismatch');
    case 'mods_dependency_unresolvable':
      return translate('errors.modsDependencyUnresolvable', { projectRef: e.project_ref });
    case 'mods_filename_conflict':
      return translate('errors.modsFilenameConflict', { filename: e.filename });
    case 'mods_already_installed':
      return translate('errors.modsAlreadyInstalled', { name: e.name });
    case 'mods_unsafe_filename':
      return translate('errors.modsUnsafeFilename', { filename: e.filename });
    case 'mods_cache_io':
      return withDetailTail(translate('errors.modsCacheIo'), e.details);
    case 'mods_instance_path':
      return withDetailTail(translate('errors.modsInstancePath', { path: e.path }), e.details);
    case 'mod_group_name_invalid': {
      const reason = e.reason;
      switch (reason) {
        case 'empty':
          return translate('errors.modGroupNameEmpty');
        case 'too_long':
          return translate('errors.modGroupNameTooLong');
        case 'control_character':
          return translate('errors.modGroupNameControl');
        case 'taken':
          return translate('errors.modGroupNameTaken', { name: e.name });
        default: {
          const _exhaustive: never = reason;
          return _exhaustive;
        }
      }
    }
    case 'mod_group_not_found':
      return translate('errors.modGroupNotFound');
    case 'mod_group_mod_gone':
      return translate('errors.modGroupModGone');
    case 'mod_groups_unusable':
      return withDetailTail(translate('errors.modGroupsUnusable', { path: e.path }), e.details);
    case 'link_target_missing':
      return translate(e.is_file ? 'errors.linkTargetMissingFile' : 'errors.linkTargetMissing', {
        path: e.path,
        target: e.target,
      });
    case 'bisect_program_open':
      return translate('errors.bisectProgramOpen');
    case 'bisect_nothing_to_do':
      return translate('errors.bisectNothingToDo');
    case 'bisect_game_running':
      return translate('errors.bisectGameRunning');
    case 'bisect_ask_game_closed':
      return translate('errors.bisectAskGameClosed');
    case 'bisect_instance_changed':
      return translate('errors.bisectInstanceChanged');
    case 'bisect_unreadable':
      return translate('errors.bisectUnreadable');
    case 'bisect_no_space':
      return translate('errors.bisectNoSpace', {
        needed: formatSize(translate, e.needed),
        free: formatSize(translate, e.free) || '0',
      });
    case 'addon_entry_is_link':
      return translate('errors.addonEntryIsLink', { name: e.name });
    case 'modpack_update_rolled_back':
      return withCause(
        e.file_name === null
          ? translate('errors.modpackUpdateRolledBackRecord')
          : translate('errors.modpackUpdateRolledBack', { file: e.file_name }),
        e.cause,
      );
    case 'content_update_rollback_incomplete':
      // `stuck` is for the log (the backend writes it there): the folder named
      // here holds everything that could not go back.
      return withCause(
        translate('errors.contentUpdateRollbackIncomplete', { folder: e.folder }),
        e.cause,
      );
    case 'content_update_unfinished':
      return translate('errors.contentUpdateUnfinished');
    case 'friend_file_invalid':
      return withDetailTail(translate('errors.friendFileInvalid'), `${e.entry}: ${e.details}`);
    case 'friend_file_too_new':
      return translate('errors.friendFileTooNew');
    case 'friend_file_changed':
      return translate('errors.friendFileChanged');
    case 'friend_name_taken':
      return translate('errors.friendNameTaken', { filename: e.filename });
    case 'friend_file_part_too_big':
      return translate('errors.friendFilePartTooBig', { file: e.file });
    case 'friend_file_too_big':
      return translate('errors.friendFileTooBig');
    case 'friend_folder_linked':
      return translate('errors.friendFolderLinked', { folder: e.folder });
    case 'modpack_invalid_archive':
      return withDetailTail(translate('errors.modpackInvalidArchive'), e.details);
    case 'modpack_format_unknown':
      return translate('errors.modpackFormatUnknown');
    case 'import_url_invalid':
      return translate('errors.importUrlInvalid', { reason: e.reason });
    case 'import_url_unsupported_source':
      return translate('errors.importUrlUnsupportedSource', { platform: e.platform });
    case 'modpack_manifest_invalid':
      return withDetailTail(
        translate('errors.modpackManifestInvalid', { format: e.format }),
        e.details,
      );
    case 'modpack_unsupported_manifest_version':
      return translate('errors.modpackUnsupportedManifestVersion', {
        format: e.format,
        version: e.version,
      });
    case 'modpack_unsupported_loader':
      return translate('errors.modpackUnsupportedLoader', {
        format: e.format,
        loaderId: e.loader_id,
      });
    case 'modpack_download_host_not_allowed':
      return translate('errors.modpackDownloadHostNotAllowed', {
        filePath: e.file_path,
        host: e.host,
      });
    case 'modpack_sha1_unavailable':
      return translate('errors.modpackSha1Unavailable', { modName: e.mod_name });
    case 'modpack_mod_distribution_disabled':
      return translate('errors.modpackModDistributionDisabled', {
        modName: e.mod_name,
        projectUrl: e.project_url,
      });
    case 'modpack_overrides_path_escape':
      return translate('errors.modpackOverridesPathEscape', { entry: e.entry });
    case 'modpack_overrides_too_large':
      return translate('errors.modpackOverridesTooLarge', {
        entry: e.entry,
        size: e.size,
        cap: e.cap,
      });
    case 'modpack_no_files_selected':
      return translate('errors.modpackNoFilesSelected');
    case 'modpack_instance_creation_failed':
      return withDetailTail(translate('errors.modpackInstanceCreationFailed'), e.details);
    case 'modpack_import_leftover':
      return withDetailTail(
        translate('errors.modpackImportLeftover', { name: e.name, path: e.path }),
        e.details,
      );
    case 'modpack_partial_failure':
      return translate('errors.modpackPartialFailure', { count: e.failed.length });
    case 'modpack_bundled_no_url':
      return translate('errors.modpackBundledNoUrl', { modName: e.mod_name });
    case 'modpack_cf_distribution_disabled':
      return translate('errors.modpackCfDistributionDisabled', { packName: e.pack_name });
    case 'manual_downloads_folder_unreadable':
      return e.path === ''
        ? withDetailTail(translate('errors.manualDownloadsFolderUnknown'), e.details)
        : withDetailTail(
            translate('errors.manualDownloadsFolderUnreadable', { path: e.path }),
            e.details,
          );
    case 'modpack_export_failed':
      return withDetailTail(translate('errors.modpackExportFailed'), e.details);
    case 'world_not_found':
      return translate('errors.worldNotFound', { folderName: e.folder_name });
    case 'world_in_use':
      return translate('errors.worldInUse', { folderName: e.folder_name });
    case 'world_level_dat_missing':
      return translate('errors.worldLevelDatMissing', { folderName: e.folder_name });
    case 'world_level_dat_only_old':
      return translate('errors.worldLevelDatOnlyOld', { folderName: e.folder_name });
    case 'world_path_invalid':
      return translate('errors.worldPathInvalid', { name: e.name, reason: e.reason });
    case 'world_name_unresolvable':
      return translate('errors.worldNameUnresolvable', { folderName: e.folder_name });
    case 'world_restore_stranded':
      return translate('errors.worldRestoreStranded', {
        worldFolder: e.world_folder,
        recoveredAt: e.recovered_at,
      });
    case 'world_recover_target_occupied':
      return translate('errors.worldRecoverTargetOccupied', {
        worldFolder: e.world_folder,
      });
    case 'screenshot_not_found':
      return translate('errors.screenshotNotFound', { filename: e.filename });
    case 'screenshot_path_invalid':
      return translate('errors.screenshotPathInvalid', { name: e.name, reason: e.reason });
    case 'backup_not_found':
      return translate('errors.backupNotFound', { filename: e.filename });
    case 'backup_corrupt':
      return withDetailTail(translate('errors.backupCorrupt', { filename: e.filename }), e.details);
    case 'world_import_not_a_world':
      return translate('errors.worldImportNotAWorld');
    case 'world_import_unsupported_source':
      return translate('errors.worldImportUnsupportedSource');
    case 'world_import_invalid_archive':
      return withDetailTail(translate('errors.worldImportInvalidArchive'), e.details);
    case 'world_import_too_large':
      return translate('errors.worldImportTooLarge');
    case 'world_import_partial_left':
      return translate('errors.worldImportPartialLeft', { folderName: e.folder_name });
    case 'world_migrate_partial_left':
      // `only_copy`: the stage holds the user's ONLY copy (a move whose
      // rename-back failed) — the sentence must say "put it back", never
      // "delete it". Same fields, opposite instruction: two keys.
      return translate(
        e.only_copy ? 'errors.worldMigrateOnlyCopyParked' : 'errors.worldMigratePartialLeft',
        { folderName: e.folder_name, targetInstance: e.target_instance },
      );
    case 'world_migrate_instance_running':
      return translate('errors.worldMigrateInstanceRunning', {
        name: e.instance_name,
        role: translate(migrationRoleKey(e.role)),
      });
    case 'transfer_instance_busy':
      return translate('errors.transferInstanceBusy', {
        name: e.instance_name,
        role: translate(
          e.role === 'source' ? 'errors.transferRoleSource' : 'errors.transferRoleTarget',
        ),
      });
    // Which file and a reason class; the raw OS or parser text is in the log.
    case 'theme_invalid':
      return describeThemeProblem(e.problem);
    case 'theme_not_found':
      return translate('errors.themeNotFound', { id: e.id });
    case 'settings_sync_failed':
      return translate('errors.settingsSyncFailed', {
        what: translate(failureWhat({ kind: e.sync_kind })),
        detail: failureDetail(translate, { file: e.file, kind: e.sync_kind, reason: e.reason }),
      });
    case 'settings_sync_file':
      return failureDetail(translate, { file: e.file, kind: e.file_kind, reason: e.reason });
    case 'settings_sync_game_running':
      return translate('errors.settingsSyncGameRunning');
    case 'settings_sync_ask_game_closed':
      return translate('errors.settingsSyncAskGameClosed');
    case 'transfer_invalid_selection':
      return translate('errors.transferInvalidSelection', { name: e.name });
    case 'transfer_refused':
      return refusalText(translate, e.refusal);
    case 'transfer_failed':
      return translate('errors.transferFailed', { cause: formatError(e.cause) });
    case 'transfer_rollback_incomplete':
      return translate('errors.transferRollbackIncomplete', { folder: e.folder });
    case 'playtime_io':
      return withDetailTail(translate('errors.playtimeIo'), e.details);
    case 'tray_io':
      return withDetailTail(translate('errors.trayIo'), e.details);
    case 'window_io':
      return withDetailTail(translate('errors.windowIo'), e.details);
    case 'update_check_failed':
      return withDetailTail(translate('errors.updateCheckFailed'), e.details);
    case 'update_verification_failed':
      return withDetailTail(translate('errors.updateVerificationFailed'), e.details);
    case 'update_install_failed':
      return withDetailTail(translate('errors.updateInstallFailed'), e.details);
    case 'update_blocked':
      // A refusal, not a failure: what to do, per block. `none` never reaches
      // the wire (the backend refuses only on the other three).
      return translate(
        e.block === 'running'
          ? 'errors.updateBlocked.running'
          : e.block === 'busy'
            ? 'errors.updateBlocked.busy'
            : 'errors.updateBlocked.unknown',
      );
    case 'quick_play_address_invalid':
      return translate('errors.quickPlayAddressInvalid', {
        address: e.address,
        reason: e.reason,
      });
    case 'import_instance_unreadable':
      return withDetailTail(
        translate('errors.importInstanceUnreadable', { launcher: e.launcher }),
        e.details,
      );
    case 'import_unsupported_loader':
      return translate('errors.importUnsupportedLoader', { loader: e.loader });
    case 'import_source_unrecognized':
      return translate('errors.importSourceUnrecognized', { path: e.path });
    case 'import_no_provenance':
      return translate('errors.importNoProvenance', { id: e.id });
    case 'import_source_missing':
      return translate('errors.importSourceMissing', { path: e.path });
    case 'servers_dat_parse':
      // `reason` is a raw fastnbt parse-error dump in two of the construction
      // sites — Opaque, so it truncates and points at Logs rather than leaking
      // English library text into the UI.
      return withDetailTail(translate('errors.serversDatParse'), e.reason);
    case 'level_dat_parse':
      // `reason` is a raw fastnbt/gzip message — Opaque, so it truncates and
      // points at Logs rather than leaking English library text into the UI.
      return withDetailTail(translate('errors.levelDatParse'), e.reason);
    case 'saved_server_name_invalid':
      return translate('errors.savedServerNameInvalid', { name: e.name, reason: e.reason });
    case 'saved_server_list_changed':
      return translate('errors.savedServerListChanged');
    case 'server_invalid_property':
      return translate('errors.serverInvalidProperty', { key: e.key, value: e.value });
    case 'server_eula_not_accepted':
      return translate('errors.serverEulaNotAccepted');
    case 'server_jar_unavailable':
      return translate('errors.serverJarUnavailable', {
        loader: e.loader,
        mcVersion: e.mc_version,
      });
    case 'server_installer_failed':
      return withDetailTail(
        translate('errors.serverInstallerFailed', { loader: e.loader }),
        e.details,
      );
    case 'server_spawn_failed':
      return withDetailTail(translate('errors.serverSpawnFailed'), e.details);
    case 'server_loader_ambiguous':
      return translate('errors.serverLoaderAmbiguous', {
        loader: e.loader,
        candidates: listOrDash(e.candidates),
      });
    case 'server_already_running':
      return translate('errors.serverAlreadyRunning');
    case 'server_upload_in_progress':
      return translate('errors.serverUploadInProgress');
    case 'server_maintenance_in_progress':
      return translate('errors.serverMaintenanceInProgress');
    case 'server_content_busy':
      return translate('errors.serverContentBusy');
    case 'server_tree_busy':
      return translate('errors.serverTreeBusy');
    case 'upload_cancelled':
      return translate('errors.uploadCancelled');
    case 'server_not_running':
      return translate('errors.serverNotRunning');
    case 'server_name_invalid':
      return translate('errors.serverNameInvalid');
    case 'server_mod_required_by_other':
      return translate('errors.serverModRequiredByOther', {
        filename: e.filename,
        requiredBy: e.required_by,
      });
    case 'server_file_invalid':
      return translate('errors.serverFileInvalid', {
        filename: e.filename,
        reason: e.reason,
      });
    case 'server_core_unsupported':
      return translate('errors.serverCoreUnsupported', { reason: e.reason });
    case 'server_content_stale':
      return translate('errors.serverContentStale');
    case 'server_world_not_created':
      return translate('errors.serverWorldNotCreated');
    case 'server_world_only_old':
      return translate('errors.serverWorldOnlyOld');
    case 'server_import_unsupported_source':
      return translate('errors.serverImportUnsupportedSource');
    case 'server_import_invalid_archive':
      return withDetailTail(translate('errors.serverImportInvalidArchive'), e.details);
    case 'server_import_too_large':
      return translate('errors.serverImportTooLarge');
    case 'server_import_not_a_server':
      return translate('errors.serverImportNotAServer');
    case 'server_import_staging_expired':
      return translate('errors.serverImportStagingExpired');
    case 'mc_version_required':
      return translate('errors.mcVersionRequired');
    case 'mc_version_unlisted':
      return translate('errors.mcVersionUnlisted', { mcVersion: e.mc_version });
    case 'mc_version_unchecked':
      return translate('errors.mcVersionUnchecked');
    case 'server_saved_mc_version_missing':
      return translate('errors.serverSavedMcVersionMissing');
    case 'server_saved_mc_version_unknown':
      return translate('errors.serverSavedMcVersionUnknown', { mcVersion: e.mc_version });
    case 'upload_not_configured':
      return translate('errors.uploadNotConfigured');
    case 'sftp_connect_failed':
      return withDetailTail(translate('errors.sftpConnectFailed'), e.details);
    case 'sftp_auth_failed':
      return translate('errors.sftpAuthFailed');
    case 'sftp_host_key_mismatch':
      return translate('errors.sftpHostKeyMismatch');
    case 'sftp_transfer_failed':
      return withDetailTail(translate('errors.sftpTransferFailed'), e.details);
    case 'data_location_busy':
      return translate('errors.dataLocationBusy');
    case 'data_location_invalid':
      // `contains_links` is about the CURRENT data, not the picked folder, so the
      // "That folder can't be used: …" frame would blame the wrong thing.
      if (e.reason === 'contains_links') return translate('errors.dataLocationContainsLinks');
      // Both are about the SESSION, not the picked folder: no "That folder can't be used" frame.
      if (e.reason === 'fallback_adopt_only')
        return translate('errors.dataLocationFallbackAdoptOnly');
      if (e.reason === 'recovery_session_dir')
        return translate('errors.dataLocationRecoverySessionDir');
      return translate('errors.dataLocationInvalid', {
        reason: dataLocationInvalidReason(e.reason),
      });
    case 'data_location_migration_failed':
      return dataLocationMigrationFailed(e);
    case 'data_location_unavailable':
      return translate('errors.dataLocationUnavailable');
    case 'data_root_unreachable':
      return dataRootUnreachable(e.path, e.problem);
    case 'data_relocation_in_progress':
      return translate(
        e.restart_required
          ? 'errors.dataRelocationRestartRequired'
          : 'errors.dataRelocationInProgress',
      );
    case 'changelog_unsupported':
      return translate('errors.changelogUnsupported');
    case 'datapack_invalid':
      return translate('errors.datapackInvalid', {
        filename: e.filename,
        reason: translate(datapackRejectionKey(e.reason)),
      });
    case 'datapack_too_large':
      // Whole megabytes: the cap is 256 MB, so sub-MB precision is noise. ICU
      // number args must be actual numbers, and the bindings type the sizes as
      // nullable — 0 is an honest "unknown" the sentence still survives.
      return translate('errors.datapackTooLarge', {
        filename: e.filename,
        sizeMb: Math.ceil((e.size_bytes ?? 0) / (1024 * 1024)),
        limitMb: Math.floor((e.limit_bytes ?? 0) / (1024 * 1024)),
      });
    case 'datapacks_unsupported_version':
      return translate('errors.datapacksUnsupportedVersion', { mcVersion: e.mc_version });
    case 'datapack_legacy_case_name':
      return translate('errors.datapackLegacyCaseName', { filename: e.filename, legacy: e.legacy });
    case 'vanilla_tweaks_unavailable':
      return translate('errors.vanillaTweaksUnavailable', { mcVersion: e.mc_version });
    case 'vanilla_tweaks_build_failed':
      return translate('errors.vanillaTweaksBuildFailed', { message: e.message });
    case 'vanilla_tweaks_bundle_too_large':
      // Same whole-megabyte treatment as the per-pack cap above.
      return translate('errors.vanillaTweaksBundleTooLarge', {
        sizeMb: Math.ceil((e.size_bytes ?? 0) / (1024 * 1024)),
        limitMb: Math.floor((e.limit_bytes ?? 0) / (1024 * 1024)),
      });
    case 'l10n_translation_invalid':
      return translate('errors.l10nTranslationInvalid', {
        key: e.key,
        reason: formatErrorReason(e.reason),
      });
    case 'l10n_format_unknown':
      return translate('errors.l10nFormatUnknown', { mcVersion: e.mc_version });
    case 'l10n_format_too_old':
      return translate('errors.l10nFormatTooOld', { mcVersion: e.mc_version });
    case 'l10n_namespace_invalid':
      return translate('errors.l10nNamespaceInvalid', { namespace: e.namespace });
    case 'l10n_lang_invalid':
      return translate('errors.l10nLangInvalid', { lang: e.lang });
    case 'l10n_prefill_key_missing':
      return translate('errors.l10nPrefillKeyMissing', { provider: e.provider });
    case 'l10n_prefill_provider':
      // `e.details` is deliberately not rendered — see ERROR_CLASS. One
      // sentence per status, shared with the Test-connection button.
      return describeProviderFailure(e, 'run');
    case 'l10n_prefill_busy':
      return translate('errors.l10nPrefillBusy');
    case 'l10n_share_bundle_invalid':
      return translate('errors.l10nShareBundleInvalid', {
        reason: bundleErrorReason(e.error),
      });
    case 'l10n_share_prefill_active':
      return translate('errors.l10nSharePrefillActive');
    case 'l10n_share_dest_reserved':
      return translate('errors.l10nShareDestReserved');
    case 'l10n_share_nothing_to_export':
      return translate('errors.l10nShareNothingToExport');
    default: {
      // Exhaustiveness guard. If a new Error variant lands in bindings.ts
      // without a case above, TypeScript will complain about the type of
      // `_exhaustive` (never vs the unhandled variant shape).
      const _exhaustive: never = e;
      return JSON.stringify(_exhaustive);
    }
  }
}

/**
 * Is this value the backend's typed `Error` union rather than a thrown one?
 *
 * The generated `typedError` runtime re-throws anything that is a JS `Error`
 * (`if (e instanceof Error) throw e;` — bindings.ts), so a `Result`'s error
 * branch is ALWAYS typed and needs no check. This guard exists only for the
 * slots that genuinely hold either: a store field written from both a Result
 * and a `catch` (serverState's `listError` / `actionErrors`), and a wrapper
 * that re-wraps a thrown transport failure (serverState's `upload`). A `kind`
 * string is the discriminant every variant of the union carries and a JS
 * `Error` does not.
 */
export function isIpcError(e: unknown): e is IpcError {
  return typeof e === 'object' && e !== null && typeof (e as { kind?: unknown }).kind === 'string';
}

/**
 * Render a value that is EITHER a typed IPC error or a thrown one.
 *
 * `formatError` alone is wrong for those slots: its `default` arm
 * JSON.stringifies, and `JSON.stringify(new Error('boom'))` is `"{}"` — a
 * transport failure would render to the user as empty braces. Route by shape
 * instead so the thrown branch shows the actual message.
 *
 * Prefer `formatError` directly wherever the value is known to be typed (any
 * `Result`'s error branch, and every `serverState` wrapper's `ok: false` arm).
 * Reach for this only where both are genuinely possible.
 */
export function describeStoreError(e: unknown): string {
  if (isIpcError(e)) return formatError(e);
  return e instanceof Error ? e.message : String(e);
}
