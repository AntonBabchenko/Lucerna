import { beforeAll, describe, expect, it } from 'vitest';
import { locale } from '$lib/i18n';
import type { Error as IpcError } from '$lib/ipc/bindings';
import {
  describeStoreError,
  ERROR_CLASS,
  formatError,
  isIpcError,
  withDetailTail,
} from '$lib/ipc/format-error';

describe('formatError', () => {
  beforeAll(() => locale.set('en'));

  const conflict: IpcError = {
    kind: 'mods_filename_conflict',
    filename: 'c.jar',
    existing_sha: 'e',
    incoming_sha: 'i',
  };

  it('says where a rolled-back pack update stopped, that nothing changed, and why', () => {
    const atFile = formatError({
      kind: 'modpack_update_rolled_back',
      file_name: 'c.jar',
      cause: conflict,
    });
    expect(atFile).toBe(
      `Nothing was changed. The pack update stopped at c.jar. ${formatError(conflict)}`,
    );
    const atRecord = formatError({
      kind: 'modpack_update_rolled_back',
      file_name: null,
      cause: { kind: 'instance_busy' },
    });
    expect(atRecord).toBe(
      `Nothing was changed. The pack update could not write the pack's record. ${formatError({ kind: 'instance_busy' })}`,
    );
  });

  // The cause used to arrive as the backend's English text: a Russian user read
  // «…на файле c.jar: Cannot place c.jar: a different file with this name already exists».
  it("words a rolled-back update's cause in the user's language", () => {
    locale.set('ru');
    try {
      const msg = formatError({
        kind: 'modpack_update_rolled_back',
        file_name: 'c.jar',
        cause: conflict,
      });
      expect(msg).toContain('Ничего не изменено');
      expect(msg).toContain('Другой файл с именем «c.jar»');
      expect(msg).not.toContain('Cannot place');
    } finally {
      locale.set('en');
    }
  });

  it('names the kept folder and the cause of an undo that could not finish, not the stuck list', () => {
    const msg = formatError({
      kind: 'content_update_rollback_incomplete',
      folder: 'C:/i/lucerna/txn/1-a-kept',
      cause: conflict,
      stuck: ['mods/a.jar (name taken)'],
    });
    expect(msg).toContain('C:/i/lucerna/txn/1-a-kept');
    expect(msg).toContain(formatError(conflict));
    expect(msg).not.toContain('name taken');
  });

  it('formats network as a clean actionable message — no url/detail leak', () => {
    const msg = formatError({
      kind: 'network',
      url: 'https://piston-meta.mojang.com/v1/version.json',
      failure: { kind: 'unreachable' },
      details: 'connection refused',
    });
    expect(msg).not.toContain('https://piston-meta.mojang.com/v1/version.json');
    expect(msg).not.toContain('connection refused');
    expect(msg).toContain('piston-meta.mojang.com');
    expect(msg.toLowerCase()).toContain('internet');
  });

  it('formats loader_unavailable with brand-canonical loader name', () => {
    const msg = formatError({
      kind: 'loader_unavailable',
      loader: 'quilt',
      mc_version: '1.21',
    });
    expect(msg).toBe('Quilt does not support Minecraft 1.21');
  });

  it('formats neoforge with PascalCase', () => {
    const msg = formatError({
      kind: 'loader_unavailable',
      loader: 'neoforge',
      mc_version: '1.20.1',
    });
    expect(msg).toBe('NeoForge does not support Minecraft 1.20.1');
  });

  it('says Lucerna does not install NeoForge builds for a snapshot', () => {
    const msg = formatError({
      kind: 'loader_builds_not_offered',
      loader: 'neoforge',
      mc_version: '26.1-snapshot-1',
    });
    expect(msg).toBe(
      'Lucerna does not install NeoForge builds for Minecraft snapshots such as 26.1-snapshot-1',
    );
  });

  it('says the NeoForge list could not be read, not that the version is unsupported', () => {
    const msg = formatError({
      kind: 'loader_versions_unreadable',
      loader: 'neoforge',
      mc_version: '26.4',
    });
    expect(msg).toBe(
      'Lucerna could not read the NeoForge version list for Minecraft 26.4: it has version numbers Lucerna does not recognise',
    );
    expect(msg).not.toMatch(/does not support/);
  });

  it('names both sides of a build that is not for this instance', () => {
    const msg = formatError({
      kind: 'mod_version_not_for_instance',
      version_mc: ['1.20.1', '1.20.2'],
      version_loaders: ['fabric', 'quilt'],
      instance_mc: '1.21.1',
      instance_loader: 'neoforge',
    });
    expect(msg).toBe(
      'This build is for Minecraft 1.20.1, 1.20.2 (Fabric, Quilt); this profile runs 1.21.1 on NeoForge.',
    );
  });

  it('never leaves a gap where a build carries no tags', () => {
    // CurseForge files may publish no loader tag at all.
    const msg = formatError({
      kind: 'mod_version_not_for_instance',
      version_mc: [],
      version_loaders: [],
      instance_mc: '1.21.1',
      instance_loader: 'forge',
    });
    expect(msg).toBe('This build is for Minecraft — (—); this profile runs 1.21.1 on Forge.');
  });

  it('formats instance_name_too_long with actual and max', () => {
    const msg = formatError({
      kind: 'instance_name_too_long',
      max: 32,
      actual: 50,
    });
    expect(msg).toBe('Instance name is too long: 50/32 characters');
  });

  it('formats hash_mismatch with the offending path', () => {
    const msg = formatError({
      kind: 'hash_mismatch',
      path: 'libraries/foo/bar/1.0/bar-1.0.jar',
      expected: 'abc123',
      got: 'def456',
    });
    expect(msg).toContain('libraries/foo/bar/1.0/bar-1.0.jar');
  });

  it('formats unit variants without field interpolation', () => {
    expect(formatError({ kind: 'already_running', instance_id: 'abc' })).toBe(
      'Minecraft is already running',
    );
    expect(formatError({ kind: 'account_not_set' })).toBe(
      'Account not set — enter your name first',
    );
    expect(formatError({ kind: 'last_instance' })).toBe(
      'Cannot delete the last instance — at least one must remain',
    );
    expect(formatError({ kind: 'no_version_selected' })).toBe('Pick a Minecraft version first');
    expect(formatError({ kind: 'instance_name_empty' })).toBe('Instance name cannot be empty');
  });

  it('formats mods_network as a clean actionable message — no triple URL, no English jargon', () => {
    const msg = formatError({
      kind: 'mods_network',
      url: 'https://api.modrinth.com/v2/search',
      failure: { kind: 'unreachable' },
      details: 'error sending request for url (https://api.modrinth.com/v2/search)',
    });
    expect(msg).not.toContain('https://api.modrinth.com/v2/search');
    expect(msg).not.toContain('error sending request');
    expect(msg).toContain('api.modrinth.com');
    expect(msg.toLowerCase()).toContain('internet');
  });

  it('formats mods_platform_auth missing as a key prompt', () => {
    expect(formatError({ kind: 'mods_platform_auth', kind_detail: 'missing' })).toContain(
      'CurseForge requires an API key',
    );
  });

  it('formats mods_sha1_mismatch as a plain verification failure', () => {
    const msg = formatError({ kind: 'mods_sha1_mismatch', expected: 'aaa', got: 'bbb' });
    // Wording softened + raw hashes dropped from the user-facing text.
    expect(msg).toContain('checksum');
    expect(msg).not.toContain('aaa');
  });

  it('formats mods_distribution_disabled with the source label', () => {
    const msg = formatError({
      kind: 'mods_distribution_disabled',
      source: 'curseforge',
      project_id: '12345',
    });
    expect(msg.toLowerCase()).toContain('disabled');
  });

  it('says what is wrong with a friend’s file', () => {
    const say = (e: object) => formatError(e as never);
    expect(say({ kind: 'friend_file_invalid', entry: 'mods/a.jar', details: 'listed twice' })).toBe(
      'Lucerna does not make files like this one: it was changed or damaged, and nothing was taken from it: mods/a.jar: listed twice',
    );
    expect(say({ kind: 'friend_file_too_new', version: 2 })).toBe(
      'This file was made by a newer Lucerna. Update Lucerna and open it again.',
    );
    expect(say({ kind: 'friend_file_changed' })).toBe(
      'The file changed after you opened it. Nothing was done: open it again to see what is in it now.',
    );
    expect(say({ kind: 'friend_name_taken', filename: 'a.jar' })).toBe(
      'Your file “a.jar” has the same name as a different file in the friend’s set. Nothing was changed: remove or rename yours and try again.',
    );
  });

  it('formats mods_filename_conflict with the filename', () => {
    const msg = formatError({
      kind: 'mods_filename_conflict',
      filename: 'jei.jar',
      existing_sha: '111',
      incoming_sha: '222',
    });
    expect(msg).toContain('jei.jar');
  });

  it('formats mods_already_installed with the installed mod’s name', () => {
    const msg = formatError({ kind: 'mods_already_installed', name: 'Fabric API' });
    expect(msg).toBe('Fabric API is already installed');
  });

  it('formats mods_unsafe_filename with the rejected filename', () => {
    const msg = formatError({ kind: 'mods_unsafe_filename', filename: '../../evil.jar' });
    expect(msg).toContain('../../evil.jar');
    expect(msg.toLowerCase()).toContain('unsafe');
  });

  it('formats the import-by-link variants with their own reason text', () => {
    // Both are `clean`: the reason is built in Rust from the link itself, so it
    // renders verbatim — no truncation, no "open Logs" tail.
    expect(
      formatError({ kind: 'import_url_invalid', reason: "unsupported scheme 'file'" } as never),
    ).toBe("That link can't be imported: unsupported scheme 'file'");
    expect(
      formatError({ kind: 'import_url_unsupported_source', platform: 'FTB' } as never),
    ).toContain('FTB');
  });

  it('formats every Modpack* variant', () => {
    expect(formatError({ kind: 'modpack_format_unknown' } as never)).toBe(
      'This file is not a recognised modpack (.mrpack or CurseForge .zip).',
    );
    expect(formatError({ kind: 'modpack_invalid_archive', details: 'bad zip' } as never)).toContain(
      'bad zip',
    );
    expect(
      formatError({
        kind: 'modpack_partial_failure',
        instance_id: 'a',
        failed: [['m', 'r']],
      } as never),
    ).toContain('1 mod skipped');
    expect(formatError({ kind: 'modpack_no_files_selected' } as never)).toBe(
      'Select at least one mod before importing.',
    );
    expect(
      formatError({
        kind: 'modpack_mod_distribution_disabled',
        mod_name: 'FooMod',
        project_url: 'https://...',
      } as never),
    ).toContain('FooMod');
  });

  it('formats auth_cancelled', () => {
    expect(formatError({ kind: 'auth_cancelled' })).toBe('Microsoft sign-in cancelled.');
  });

  it('formats auth_failed with stage and details', () => {
    expect(formatError({ kind: 'auth_failed', stage: 'xsts', details: 'no Xbox account' })).toBe(
      'Microsoft sign-in failed at xsts: no Xbox account',
    );
  });

  it('formats microsoft_sign_in_expired as a sign-in to redo, with no raw tail', () => {
    expect(formatError({ kind: 'microsoft_sign_in_expired' })).toBe(
      "This account's saved Microsoft sign-in can no longer be used. Sign in again.",
    );
  });

  it('formats no_minecraft_profile', () => {
    expect(formatError({ kind: 'no_minecraft_profile' })).toBe(
      "You weren't signed in: this Microsoft account doesn't own Minecraft. Buy a copy and sign in again, or use an account that already owns one.",
    );
  });

  it('formats auth_pending_approval', () => {
    expect(formatError({ kind: 'auth_pending_approval' })).toBe(
      "Microsoft hasn't approved Lucerna's app registration yet. This sign-in will work once approved. Use an offline account in the meantime.",
    );
  });

  it('renders offline_name_invalid with the name and a localized reason', () => {
    const msg = formatError({
      kind: 'offline_name_invalid',
      name: 'Игрок',
      reason: 'invalid_chars',
    });
    expect(msg).toContain('Игрок');
    expect(msg).not.toMatch(/^\{/);
    expect(msg).toContain('Latin');
  });

  it('formats a known error in Russian', () => {
    locale.set('ru');
    const msg = formatError({ kind: 'already_running', instance_id: 'abc' });
    expect(msg).toBe('Minecraft уже запущен');
    locale.set('en');
  });

  // A channel missing from CONSENTED_CHANNEL_LABELS still renders a whole
  // sentence — it just names nothing. So asserting "the message mentions the
  // setting" is not enough on its own; the last assertion is what proves the
  // channel is actually mapped rather than falling through to the generic.
  it('names the Settings toggle behind each consented channel', () => {
    const ping = formatError({ kind: 'consented_channel_disabled', channel: 'server_ping' });
    expect(ping).toContain('Show status for my saved servers');

    const ai = formatError({ kind: 'consented_channel_disabled', channel: 'ai_translation' });
    expect(ai).toContain('AI translation');

    const unmapped = formatError({ kind: 'consented_channel_disabled', channel: 'not_a_channel' });
    expect(ai).not.toBe(unmapped);
  });

  // Exhaustive table: one sample per Error variant. Typing it as a
  // Record keyed by `IpcError['kind']` makes TypeScript fail the build if a
  // new variant lands in bindings.ts without a sample here — complementing
  // the `_exhaustive: never` guard inside formatError itself. The runtime
  // assertions then prove every variant resolves to real translated copy
  // (not the raw i18n key, not the JSON.stringify exhaustiveness fallback).
  describe('every Error variant resolves to real copy', () => {
    beforeAll(() => locale.set('en'));

    const samples: Record<IpcError['kind'], IpcError> = {
      network: {
        kind: 'network',
        url: 'https://leak.test/net',
        failure: { kind: 'other' },
        details: 'RAW_TRANSPORT_DETAIL',
      },
      host_not_allowed: { kind: 'host_not_allowed', url: 'https://x/y' },
      consented_channel_disabled: { kind: 'consented_channel_disabled', channel: 'server_ping' },
      update_check_failed: { kind: 'update_check_failed', details: 'd' },
      update_verification_failed: { kind: 'update_verification_failed', details: 'd' },
      update_install_failed: { kind: 'update_install_failed', details: 'd' },
      update_blocked: { kind: 'update_blocked', block: 'running' },
      keyring: { kind: 'keyring', op: 'write', details: 'Platform secure storage failure: x' },
      hash_mismatch: { kind: 'hash_mismatch', path: 'p.jar', expected: 'a', got: 'b' },
      java_spawn: { kind: 'java_spawn', details: 'no java' },
      java_unusable: {
        kind: 'java_unusable',
        path: 'C:\\jdk8\\bin\\javaw.exe',
        origin: { kind: 'instance' },
        reason: { kind: 'too_old', found: 8, required: 21 },
      },
      java_settings_unreadable: { kind: 'java_settings_unreadable', details: 'expected value' },
      managed_java_missing: { kind: 'managed_java_missing', component: 'java-runtime-delta' },
      client_jar_invalid: { kind: 'client_jar_invalid', mc_version: '1.20.1', missing: false },
      jre_unavailable: {
        kind: 'jre_unavailable',
        component: 'java-runtime-delta',
        major: 21,
        stage: 'game_runtime',
        reason: {
          kind: 'download',
          cause: {
            kind: 'network',
            url: 'https://piston-meta.mojang.com/x',
            failure: { kind: 'unreachable' },
            details: 'RAW_TRANSPORT_DETAIL',
          },
        },
      },
      already_running: { kind: 'already_running', instance_id: 'abc' },
      account_not_set: { kind: 'account_not_set' },
      instance_busy: { kind: 'instance_busy' },
      auth_cancelled: { kind: 'auth_cancelled' },
      auth_failed: { kind: 'auth_failed', stage: 'xsts', details: 'd' },
      microsoft_sign_in_expired: { kind: 'microsoft_sign_in_expired' },
      no_minecraft_profile: { kind: 'no_minecraft_profile' },
      auth_pending_approval: { kind: 'auth_pending_approval' },
      cosmetic_image_invalid: { kind: 'cosmetic_image_invalid', details: 'skin must be 64x64' },
      skin_library: { kind: 'skin_library', details: 'entry not found' },
      unknown_version: { kind: 'unknown_version', id: '1.21' },
      loader_unavailable: { kind: 'loader_unavailable', loader: 'fabric', mc_version: '1.21' },
      loader_builds_not_offered: {
        kind: 'loader_builds_not_offered',
        loader: 'neoforge',
        mc_version: '26.1-snapshot-1',
      },
      loader_versions_unreadable: {
        kind: 'loader_versions_unreadable',
        loader: 'neoforge',
        mc_version: '26.4',
      },
      unsupported_platform: { kind: 'unsupported_platform', os: 'plan9', arch: 'sparc' },
      io: { kind: 'io', path: 'p', details: 'd' },
      last_instance: { kind: 'last_instance' },
      no_version_selected: { kind: 'no_version_selected' },
      instance_not_found: { kind: 'instance_not_found', id: 'i1' },
      forge_promotions_unavailable: { kind: 'forge_promotions_unavailable', flavor: 'forge' },
      forge_maven_metadata_parse_failed: {
        kind: 'forge_maven_metadata_parse_failed',
        details: 'd',
      },
      forge_no_build_for: { kind: 'forge_no_build_for', mc: '1.20.1', fv: '47.0.0' },
      forge_installer_corrupted: {
        kind: 'forge_installer_corrupted',
        mc: '1.20.1',
        fv: '47.0.0',
        details: 'd',
      },
      forge_installer_unverifiable: {
        kind: 'forge_installer_unverifiable',
        mc: '1.20.1',
        fv: '47.0.0',
      },
      forge_unsupported_processor: { kind: 'forge_unsupported_processor', coord: 'a:b:c' },
      forge_patcher_failed: { kind: 'forge_patcher_failed', processor: 'ss', details: 'd' },
      forge_processor_output_mismatch: {
        kind: 'forge_processor_output_mismatch',
        processor: 'net.minecraftforge:jarsplitter:1.1.4',
        details: 'd',
      },
      forge_mappings_missing: { kind: 'forge_mappings_missing', mc: '1.20.1' },
      instance_name_empty: { kind: 'instance_name_empty' },
      instance_name_too_long: { kind: 'instance_name_too_long', max: 32, actual: 50 },
      instance_dir_name_empty: { kind: 'instance_dir_name_empty' },
      instance_dir_name_taken: { kind: 'instance_dir_name_taken', name: 'My-Pack' },
      instance_dir_name_reserved: { kind: 'instance_dir_name_reserved', name: 'CON' },
      instance_dir_locked: { kind: 'instance_dir_locked', name: 'My-Pack' },
      path_not_launchable: { kind: 'path_not_launchable', data_root: false },
      mods_network: {
        kind: 'mods_network',
        url: 'https://leak.test/mods',
        failure: { kind: 'other' },
        details: 'RAW_TRANSPORT_DETAIL',
      },
      mods_platform_auth: { kind: 'mods_platform_auth', kind_detail: 'missing' },
      mods_platform_unreachable: {
        kind: 'mods_platform_unreachable',
        url: 'https://api.curseforge.com',
      },
      mods_distribution_disabled: {
        kind: 'mods_distribution_disabled',
        source: 'curseforge',
        project_id: '1',
      },
      server_match_stale: { kind: 'server_match_stale' },
      mods_not_found: { kind: 'mods_not_found', source: 'modrinth' },
      mod_version_not_for_instance: {
        kind: 'mod_version_not_for_instance',
        version_mc: ['1.20.1'],
        version_loaders: ['fabric'],
        instance_mc: '1.21.1',
        instance_loader: 'neoforge',
      },
      mods_platform_unsupported: { kind: 'mods_platform_unsupported', source: 'ftb' },
      changelog_unsupported: { kind: 'changelog_unsupported' },
      mods_decode: { kind: 'mods_decode', source: 'modrinth', details: 'd' },
      mods_sha1_unavailable: { kind: 'mods_sha1_unavailable' },
      mods_sha1_mismatch: { kind: 'mods_sha1_mismatch', expected: 'a', got: 'b' },
      mods_dependency_unresolvable: {
        kind: 'mods_dependency_unresolvable',
        project_ref: 'jei',
      },
      mods_filename_conflict: {
        kind: 'mods_filename_conflict',
        filename: 'jei.jar',
        existing_sha: '1',
        incoming_sha: '2',
      },
      mods_already_installed: { kind: 'mods_already_installed', name: 'Fabric API' },
      mods_unsafe_filename: { kind: 'mods_unsafe_filename', filename: '../../evil.jar' },
      mods_cache_io: { kind: 'mods_cache_io', details: 'd' },
      mods_instance_path: { kind: 'mods_instance_path', path: 'p', details: 'd' },
      mod_group_name_invalid: { kind: 'mod_group_name_invalid', name: 'Graphics', reason: 'taken' },
      mod_group_not_found: { kind: 'mod_group_not_found' },
      mod_group_mod_gone: { kind: 'mod_group_mod_gone' },
      mod_groups_unusable: { kind: 'mod_groups_unusable', path: 'mod-groups.json', details: 'd' },
      link_target_missing: {
        kind: 'link_target_missing',
        path: 'p-link',
        target: 't-gone',
        is_file: false,
      },
      bisect_program_open: { kind: 'bisect_program_open' },
      bisect_nothing_to_do: { kind: 'bisect_nothing_to_do' },
      bisect_game_running: { kind: 'bisect_game_running' },
      bisect_ask_game_closed: { kind: 'bisect_ask_game_closed' },
      bisect_instance_changed: { kind: 'bisect_instance_changed' },
      bisect_unreadable: { kind: 'bisect_unreadable' },
      bisect_no_space: { kind: 'bisect_no_space', needed: 4 * 1024 ** 3, free: 1024 ** 3 },
      addon_entry_is_link: { kind: 'addon_entry_is_link', name: 'Dev Pack' },
      modpack_update_rolled_back: {
        kind: 'modpack_update_rolled_back',
        file_name: 'c.jar',
        cause: { kind: 'instance_busy' },
      },
      content_update_rollback_incomplete: {
        kind: 'content_update_rollback_incomplete',
        folder: 'f-kept',
        cause: { kind: 'instance_busy' },
        stuck: ['s'],
      },
      content_update_unfinished: { kind: 'content_update_unfinished', folder: 'f' },
      modpack_invalid_archive: { kind: 'modpack_invalid_archive', details: 'd' },
      friend_file_invalid: { kind: 'friend_file_invalid', entry: 'mods/a.jar', details: 'd' },
      friend_file_too_new: { kind: 'friend_file_too_new', version: 2 },
      friend_file_changed: { kind: 'friend_file_changed' },
      friend_name_taken: { kind: 'friend_name_taken', filename: 'a.jar' },
      friend_file_part_too_big: { kind: 'friend_file_part_too_big', file: 'resourcepacks/a.zip' },
      friend_file_too_big: { kind: 'friend_file_too_big' },
      friend_folder_linked: { kind: 'friend_folder_linked', folder: 'config' },
      modpack_format_unknown: { kind: 'modpack_format_unknown' },
      import_url_invalid: { kind: 'import_url_invalid', reason: 'unsupported scheme' },
      import_url_unsupported_source: { kind: 'import_url_unsupported_source', platform: 'ftb' },
      modpack_manifest_invalid: {
        kind: 'modpack_manifest_invalid',
        format: 'mrpack',
        details: 'd',
      },
      modpack_unsupported_manifest_version: {
        kind: 'modpack_unsupported_manifest_version',
        format: 'mrpack',
        version: 2,
      },
      modpack_unsupported_loader: {
        kind: 'modpack_unsupported_loader',
        format: 'mrpack',
        loader_id: 'liteloader',
      },
      modpack_download_host_not_allowed: {
        kind: 'modpack_download_host_not_allowed',
        host: 'evil.test',
        file_path: 'mods/x.jar',
      },
      modpack_sha1_unavailable: { kind: 'modpack_sha1_unavailable', mod_name: 'JEI' },
      modpack_mod_distribution_disabled: {
        kind: 'modpack_mod_distribution_disabled',
        mod_name: 'JEI',
        project_url: 'https://x',
      },
      modpack_overrides_path_escape: { kind: 'modpack_overrides_path_escape', entry: '../x' },
      modpack_overrides_too_large: {
        kind: 'modpack_overrides_too_large',
        entry: 'x',
        size: 999,
        cap: 100,
      },
      modpack_no_files_selected: { kind: 'modpack_no_files_selected' },
      modpack_instance_creation_failed: {
        kind: 'modpack_instance_creation_failed',
        details: 'd',
      },
      modpack_import_leftover: {
        kind: 'modpack_import_leftover',
        name: 'RLCraft',
        path: 'C:\\data\\instances\\rlcraft',
        details: 'd',
      },
      modpack_partial_failure: {
        kind: 'modpack_partial_failure',
        instance_id: 'i1',
        failed: [['m', 'r']],
      },
      modpack_bundled_no_url: { kind: 'modpack_bundled_no_url', mod_name: 'JEI' },
      modpack_cf_distribution_disabled: {
        kind: 'modpack_cf_distribution_disabled',
        pack_name: 'ATM9',
      },
      modpack_export_failed: { kind: 'modpack_export_failed', details: 'd' },
      manual_downloads_folder_unreadable: {
        kind: 'manual_downloads_folder_unreadable',
        path: 'C:/Users/u/Downloads',
        details: 'access denied',
      },
      world_not_found: { kind: 'world_not_found', instance_id: 'i1', folder_name: 'world' },
      world_in_use: { kind: 'world_in_use', folder_name: 'world' },
      world_level_dat_missing: { kind: 'world_level_dat_missing', folder_name: 'world' },
      world_level_dat_only_old: { kind: 'world_level_dat_only_old', folder_name: 'world' },
      world_path_invalid: { kind: 'world_path_invalid', name: 'world', reason: 'bad' },
      world_name_unresolvable: { kind: 'world_name_unresolvable', folder_name: 'world' },
      world_restore_stranded: {
        kind: 'world_restore_stranded',
        world_folder: 'World1',
        recovered_at: '.tmp-restoring-World1-0',
      },
      world_recover_target_occupied: {
        kind: 'world_recover_target_occupied',
        world_folder: 'World1',
      },
      screenshot_not_found: {
        kind: 'screenshot_not_found',
        instance_id: 'i1',
        filename: 'shot.png',
      },
      screenshot_path_invalid: { kind: 'screenshot_path_invalid', name: '../x', reason: 'bad' },
      backup_not_found: {
        kind: 'backup_not_found',
        instance_id: 'i1',
        world_folder: 'world',
        filename: 'b.zip',
      },
      backup_corrupt: { kind: 'backup_corrupt', filename: 'b.zip', details: 'd' },
      world_import_not_a_world: { kind: 'world_import_not_a_world' },
      world_import_unsupported_source: { kind: 'world_import_unsupported_source' },
      world_import_invalid_archive: { kind: 'world_import_invalid_archive', details: 'd' },
      world_import_too_large: { kind: 'world_import_too_large', size: 3, cap: 2 },
      world_import_partial_left: { kind: 'world_import_partial_left', folder_name: 'World (2)' },
      world_migrate_partial_left: {
        kind: 'world_migrate_partial_left',
        folder_name: '.tmp-migrate-copy-World-1',
        target_instance: 'Survival 1.21',
        only_copy: false,
      },
      world_migrate_instance_running: {
        kind: 'world_migrate_instance_running',
        instance_name: 'Survival 1.21',
        role: 'target',
      },
      transfer_instance_busy: {
        kind: 'transfer_instance_busy',
        instance_name: 'Old pack',
        role: 'source',
      },
      theme_invalid: { kind: 'theme_invalid', problem: { reason: 'not_a_theme' } },
      theme_not_found: { kind: 'theme_not_found', id: 'forest' },
      transfer_invalid_selection: { kind: 'transfer_invalid_selection', name: 'mods' },
      settings_sync_failed: {
        kind: 'settings_sync_failed',
        sync_kind: 'servers',
        file: 'shared',
        reason: 'damaged',
      },
      settings_sync_file: {
        kind: 'settings_sync_file',
        file: 'game',
        file_kind: 'servers',
        reason: 'no_access',
        path: 'C:/i/.minecraft/servers.dat',
        details: 'Access is denied. (os error 5)',
      },
      settings_sync_game_running: { kind: 'settings_sync_game_running' },
      settings_sync_ask_game_closed: { kind: 'settings_sync_ask_game_closed' },
      transfer_refused: {
        kind: 'transfer_refused',
        refusal: { kind: 'overlap', rel: 'schematics' },
      },
      transfer_failed: {
        kind: 'transfer_failed',
        cause: { kind: 'io', path: 'C:/x', details: 'd' },
      },
      transfer_rollback_incomplete: {
        kind: 'transfer_rollback_incomplete',
        folder: 'C:/x/lucerna/txn/1-a',
        cause: { kind: 'io', path: 'C:/x', details: 'd' },
        stuck: ['schematics/a.nbt (name taken)'],
      },
      playtime_io: { kind: 'playtime_io', details: 'd' },
      tray_io: { kind: 'tray_io', details: 'd' },
      window_io: { kind: 'window_io', details: 'd' },
      mc_logs_upload: { kind: 'mc_logs_upload', details: 'd' },
      quick_play_address_invalid: {
        kind: 'quick_play_address_invalid',
        address: 'bad host',
        reason: 'contains whitespace or control characters',
      },
      import_instance_unreadable: {
        kind: 'import_instance_unreadable',
        launcher: 'prism',
        details: 'mmc-pack.json missing',
      },
      import_unsupported_loader: { kind: 'import_unsupported_loader', loader: 'liteloader' },
      import_source_unrecognized: { kind: 'import_source_unrecognized', path: 'C:/tmp/x' },
      import_no_provenance: { kind: 'import_no_provenance', id: 'abc' },
      import_source_missing: { kind: 'import_source_missing', path: 'C:/x/y' },
      servers_dat_parse: { kind: 'servers_dat_parse', reason: 'bad tag' },
      level_dat_parse: { kind: 'level_dat_parse', reason: 'invalid tag id 99' },
      saved_server_name_invalid: {
        kind: 'saved_server_name_invalid',
        name: 'x',
        reason: 'empty name',
      },
      offline_name_invalid: {
        kind: 'offline_name_invalid',
        name: 'Игрок',
        reason: 'invalid_chars',
      },
      saved_server_list_changed: { kind: 'saved_server_list_changed' },
      server_invalid_property: {
        kind: 'server_invalid_property',
        key: 'max-players',
        value: '-1',
        reason: 'must be positive',
      },
      server_eula_not_accepted: { kind: 'server_eula_not_accepted' },
      server_jar_unavailable: {
        kind: 'server_jar_unavailable',
        loader: 'fabric',
        mc_version: '1.21',
        reason: 'no server download in manifest',
      },
      server_installer_failed: {
        kind: 'server_installer_failed',
        loader: 'forge',
        details: 'exit 1',
      },
      server_spawn_failed: { kind: 'server_spawn_failed', details: 'ENOENT java' },
      server_loader_ambiguous: {
        kind: 'server_loader_ambiguous',
        loader: 'Forge',
        candidates: [
          'libraries/net/minecraftforge/forge/1.20.1-47.2.0',
          'libraries/net/minecraftforge/forge/1.20.1-47.3.0',
        ],
      },
      server_already_running: { kind: 'server_already_running', id: 'srv-1' },
      server_world_not_created: { kind: 'server_world_not_created' },
      server_world_only_old: { kind: 'server_world_only_old' },
      server_upload_in_progress: { kind: 'server_upload_in_progress', id: 'srv-1' },
      server_maintenance_in_progress: { kind: 'server_maintenance_in_progress', id: 'srv-1' },
      server_content_busy: { kind: 'server_content_busy', id: 'srv-1' },
      server_tree_busy: { kind: 'server_tree_busy', id: 'srv-1' },
      upload_cancelled: { kind: 'upload_cancelled' },
      server_not_running: { kind: 'server_not_running', id: 'srv-1' },
      server_mod_required_by_other: {
        kind: 'server_mod_required_by_other',
        filename: 'libraryferret.jar',
        required_by: 'bettervillage.jar',
      },
      server_file_invalid: {
        kind: 'server_file_invalid',
        filename: 'C:evil.jar',
        reason: 'invalid filename',
      },
      server_core_unsupported: {
        kind: 'server_core_unsupported',
        reason: 'this server core does not load mods',
      },
      server_content_stale: { kind: 'server_content_stale' },
      server_name_invalid: { kind: 'server_name_invalid', reason: 'duplicate' },
      upload_not_configured: { kind: 'upload_not_configured' },
      sftp_connect_failed: { kind: 'sftp_connect_failed', details: 'connection refused' },
      sftp_auth_failed: { kind: 'sftp_auth_failed', details: 'wrong password' },
      sftp_host_key_mismatch: { kind: 'sftp_host_key_mismatch', expected: 'aabbcc', got: 'ddeeff' },
      sftp_transfer_failed: { kind: 'sftp_transfer_failed', details: 'disk full' },
      server_import_unsupported_source: { kind: 'server_import_unsupported_source' },
      server_import_invalid_archive: { kind: 'server_import_invalid_archive', details: 'bad zip' },
      server_import_too_large: { kind: 'server_import_too_large', size: 3, cap: 2 },
      server_import_not_a_server: { kind: 'server_import_not_a_server' },
      server_import_staging_expired: { kind: 'server_import_staging_expired', token: 'tok-1' },
      mc_version_required: { kind: 'mc_version_required' },
      mc_version_unlisted: { kind: 'mc_version_unlisted', mc_version: '1.20.l' },
      mc_version_unchecked: { kind: 'mc_version_unchecked' },
      server_saved_mc_version_missing: { kind: 'server_saved_mc_version_missing' },
      server_saved_mc_version_unknown: {
        kind: 'server_saved_mc_version_unknown',
        mc_version: '1.20.l',
      },
      data_location_busy: { kind: 'data_location_busy' },
      data_location_invalid: { kind: 'data_location_invalid', reason: 'not_empty' },
      data_location_migration_failed: {
        kind: 'data_location_migration_failed',
        reason: 'disk full',
        partial_copy_left: null,
        restore_incomplete: false,
      },
      data_location_unavailable: { kind: 'data_location_unavailable' },
      data_root_unreachable: {
        kind: 'data_root_unreachable',
        path: '/media/usb/Lucerna',
        problem: { kind: 'missing' },
      },
      data_relocation_in_progress: { kind: 'data_relocation_in_progress', restart_required: false },
      datapack_invalid: {
        kind: 'datapack_invalid',
        filename: 'MyPack.rar',
        reason: 'not_a_zip',
      },
      datapack_too_large: {
        kind: 'datapack_too_large',
        filename: 'huge.zip',
        size_bytes: 300 * 1024 * 1024,
        limit_bytes: 256 * 1024 * 1024,
      },
      datapacks_unsupported_version: {
        kind: 'datapacks_unsupported_version',
        mc_version: '1.12.2',
      },
      datapack_legacy_case_name: {
        kind: 'datapack_legacy_case_name',
        filename: 'Pack.zip',
        legacy: 'Pack.ZIP',
      },
      vanilla_tweaks_unavailable: {
        kind: 'vanilla_tweaks_unavailable',
        mc_version: '1.12.2',
      },
      // The message is the upstream service's own wording, kept verbatim.
      vanilla_tweaks_build_failed: {
        kind: 'vanilla_tweaks_build_failed',
        message: 'no packs selected',
      },
      vanilla_tweaks_bundle_too_large: {
        kind: 'vanilla_tweaks_bundle_too_large',
        size_bytes: 3 * 1024 * 1024 * 1024,
        limit_bytes: 2 * 1024 * 1024 * 1024,
      },
      // `reason` is a nested tagged enum (`FormatError`), the first exported
      // type in this crate to carry another exported tagged enum as a field.
      // The sample uses the specifier the validator exists to catch: `%d` is
      // not valid Minecraft syntax, and a mismatch renders the raw template
      // in game rather than throwing, so nothing but this check would notice.
      l10n_translation_invalid: {
        kind: 'l10n_translation_invalid',
        key: 'item.create.wrench',
        reason: { kind: 'unsupported_specifier', specifier: 'd' },
      },
      l10n_format_unknown: { kind: 'l10n_format_unknown', mc_version: '1.21.1' },
      l10n_format_too_old: { kind: 'l10n_format_too_old', mc_version: '1.12.2' },
      // The IPC-boundary guard added alongside `l10n_translation_invalid`'s
      // reuse in `l10n::pack::build`: a `namespace`/`lang` that would corrupt
      // a composed zip-entry path if persisted verbatim, refused before it
      // ever reaches the override store.
      l10n_namespace_invalid: { kind: 'l10n_namespace_invalid', namespace: '../../evil' },
      l10n_lang_invalid: { kind: 'l10n_lang_invalid', lang: '../../evil' },
      l10n_prefill_key_missing: { kind: 'l10n_prefill_key_missing', provider: 'anthropic' },
      // `details` carries a provider's raw error body, which can echo the API
      // key back. The sample puts a key-shaped string there so the transport
      // policy assertion above proves it never reaches the rendered message.
      l10n_prefill_provider: {
        kind: 'l10n_prefill_provider',
        provider: 'anthropic',
        status: 401,
        details: 'invalid x-api-key: sk-ant-LEAKED-SECRET',
      },
      l10n_prefill_busy: { kind: 'l10n_prefill_busy' },
      // The share bundle is hostile input — a file a stranger sent. Its
      // rejection reason is a nested tagged enum (`BundleError`), so this
      // sample only proves the outer sentence renders; the nested clause is
      // pinned by the focused `schema_too_new` case below, because the
      // `startsWith('errors.')` assertion here only inspects the START of the
      // string and would miss an unresolved key interpolated mid-sentence.
      // `looks_like_resource_pack` is deliberately unused by this generic
      // formatter — the import dialog renders the richer hint for that case.
      l10n_share_bundle_invalid: {
        kind: 'l10n_share_bundle_invalid',
        error: { kind: 'no_metadata', looks_like_resource_pack: true },
      },
      l10n_share_prefill_active: { kind: 'l10n_share_prefill_active' },
      l10n_share_dest_reserved: { kind: 'l10n_share_dest_reserved' },
      l10n_share_nothing_to_export: { kind: 'l10n_share_nothing_to_export' },
      isolation: { kind: 'isolation', problem: { kind: 'unsupported_os' } },
    };

    it.each(Object.entries(samples))('renders real copy for %s', (_kind, sample) => {
      const msg = formatError(sample);
      // Non-empty string.
      expect(typeof msg).toBe('string');
      expect(msg.length).toBeGreaterThan(0);
      // Not the JSON.stringify exhaustiveness fallback (variant has a case).
      expect(msg).not.toBe(JSON.stringify(sample));
      // i18n resolved — a missing key echoes the raw `errors.<key>` path, and
      // every key passed in formatError starts with `errors.`.
      expect(msg.startsWith('errors.')).toBe(false);
      // Policy: transport variants never leak the raw url or transport detail.
      if (ERROR_CLASS[sample.kind] === 'transport') {
        if ('url' in sample && sample.url) expect(msg).not.toContain(sample.url);
        if ('details' in sample && sample.details) expect(msg).not.toContain(sample.details);
      }
    });

    it('has a distinct sample for every Error variant (Record completeness)', () => {
      // Both `samples` and `ERROR_CLASS` are `Record<IpcError['kind'], …>`, so
      // the build fails if either omits a `kind`. The runtime complement the
      // type system does NOT catch is a *duplicate* key in a literal, which
      // collapses two entries into one and shrinks that object's key set. We
      // catch it without a magic number by cross-checking the two independent
      // literals against each other: a duplicate in one makes its key set a
      // strict subset of the other's. Adding a new variant needs no edit here.
      const sampleKeys = Object.keys(samples).sort();
      const classKeys = Object.keys(ERROR_CLASS).sort();
      expect(sampleKeys).toEqual(classKeys);
    });

    it('classifies every Error variant (ERROR_CLASS completeness)', () => {
      // Every sampled variant resolves to a class (no `undefined`), proving
      // ERROR_CLASS covers the full variant set the samples exercise — the
      // runtime complement to the compile-time Record check, with no count to
      // bump when variants change.
      for (const kind of Object.keys(samples) as IpcError['kind'][]) {
        expect(ERROR_CLASS[kind]).toBeDefined();
      }
    });

    const opaqueKinds = (Object.keys(samples) as IpcError['kind'][]).filter(
      (k) => ERROR_CLASS[k] === 'opaque',
    );

    it.each(opaqueKinds)('opaque %s truncates a long detail and points at Logs', (kind) => {
      const base = samples[kind];
      // Most opaque variants carry the free-form text in `details`;
      // servers_dat_parse uses `reason`. Override whichever this variant renders.
      const longField =
        'details' in base ? { details: 'x'.repeat(200) } : { reason: 'x'.repeat(200) };
      const sample = { ...base, ...longField } as IpcError;
      const msg = formatError(sample);
      expect(msg).toContain('… (open Logs for full text)');
      expect(msg).not.toContain('x'.repeat(200));
    });
  });

  it('truncates a long java_spawn detail + points at Logs', () => {
    const msg = formatError({ kind: 'java_spawn', details: 'x'.repeat(200) });
    expect(msg).toContain('… (open Logs for full text)');
    expect(msg).not.toContain('x'.repeat(200));
  });

  // The nested `BundleError` is the only part of a share rejection the sample
  // sweep cannot vouch for: it lands mid-sentence, past the `startsWith`
  // check. Pinning the interpolated case proves two things at once — the
  // reason resolved to real copy rather than a raw `errors.…` key, and its
  // numeric arg was passed as a number (ICU rejects a string here, which would
  // surface as the argument dropping out of the rendered sentence).
  it('renders a share bundle rejection with its interpolated schema version', () => {
    const sample: IpcError = {
      kind: 'l10n_share_bundle_invalid',
      error: { kind: 'schema_too_new', found: 9 },
    };
    const msg = formatError(sample);
    expect(msg).toBe(
      "Couldn't read the translations file: it was made by a newer Lucerna (format 9)",
    );
    // Not raw JSON, and no unresolved key leaked into the middle of the text.
    expect(msg).not.toBe(JSON.stringify(sample));
    expect(msg).not.toContain('errors.');
    expect(msg).not.toContain('schema_too_new');
  });

  it('maps the adopt-validation reasons to human clauses', () => {
    expect(formatError({ kind: 'data_location_invalid', reason: 'not_a_data_root' })).toContain(
      "doesn't contain Lucerna data",
    );
    expect(formatError({ kind: 'data_location_invalid', reason: 'not_writable' })).toContain(
      "can't be written to",
    );
  });

  describe('data-folder move errors', () => {
    type MoveFailed = Extract<IpcError, { kind: 'data_location_migration_failed' }>;
    const failed = (over: Partial<MoveFailed>) =>
      formatError({
        kind: 'data_location_migration_failed',
        reason: 'disk full',
        partial_copy_left: null,
        restore_incomplete: false,
        ...over,
      });

    it('keeps the raw reason as the tail and says the data is unchanged', () => {
      expect(failed({})).toBe(
        'Moving the data folder failed: disk full. Your data is unchanged in its current folder.',
      );
      expect(failed({ reason: '' })).toBe(
        'Moving the data folder failed. Your data is unchanged in its current folder.',
      );
      expect(failed({ reason: 'disk full.' })).not.toContain('..');
    });

    it('names the copy that was left behind — after a rolled-back switch it may be complete', () => {
      const msg = failed({ partial_copy_left: 'D:\\Games\\LucernaData' });
      expect(msg).toContain('Your data is unchanged');
      expect(msg).not.toContain('incomplete');
      expect(msg).toContain('Delete it before trying again.');
      expect(msg).toContain('A copy of the data was left at "D:\\Games\\LucernaData"');
    });

    it('never claims "unchanged" when the rollback did not complete', () => {
      const msg = failed({ restore_incomplete: true });
      expect(msg).not.toContain('unchanged');
      expect(msg).toContain('could not fully undo the switch');
    });

    it('gives the relocation gate two texts, keyed on restart_required, classed clean', () => {
      expect(formatError({ kind: 'data_relocation_in_progress', restart_required: false })).toBe(
        'The data folder is being moved. Wait for the move to finish.',
      );
      expect(formatError({ kind: 'data_relocation_in_progress', restart_required: true })).toBe(
        'The data folder has been moved. Restart Lucerna to continue.',
      );
      expect(ERROR_CLASS.data_relocation_in_progress).toBe('clean');
    });

    it('does not blame the picked folder for links in the CURRENT data', () => {
      const msg = formatError({ kind: 'data_location_invalid', reason: 'contains_links' });
      expect(msg).toContain('symbolic links');
      expect(msg).not.toContain("That folder can't be used");
    });

    it('explains the two recovery-session refusals without the "that folder" frame', () => {
      const adoptOnly = formatError({
        kind: 'data_location_invalid',
        reason: 'fallback_adopt_only',
      });
      expect(adoptOnly).toContain('already holds Lucerna data');
      expect(adoptOnly).not.toContain("That folder can't be used");
      const sessionDir = formatError({
        kind: 'data_location_invalid',
        reason: 'recovery_session_dir',
      });
      expect(sessionDir).toContain('temporary session');
      expect(sessionDir).not.toContain("That folder can't be used");
    });

    it('an update refusal says what to do, per block, and is a clean refusal', () => {
      expect(formatError({ kind: 'update_blocked', block: 'running' })).toContain(
        'Close Minecraft and stop your servers',
      );
      expect(formatError({ kind: 'update_blocked', block: 'busy' })).toContain(
        'Wait for the running operation',
      );
      expect(formatError({ kind: 'update_blocked', block: 'unknown' })).toContain(
        "couldn't check whether a game or a server is running",
      );
      expect(ERROR_CLASS.update_blocked).toBe('clean');
    });
  });

  describe('keyring', () => {
    it('headlines the operation, never "invalid" or "IO error", and keeps the tail', () => {
      expect(formatError({ kind: 'keyring', op: 'read', details: 'd' })).toContain(
        "Couldn't read from the system keyring",
      );
      expect(formatError({ kind: 'keyring', op: 'write', details: 'd' })).toContain(
        "Couldn't save to the system keyring",
      );
      expect(formatError({ kind: 'keyring', op: 'delete', details: 'd' })).toContain(
        "Couldn't delete from the system keyring",
      );
      expect(formatError({ kind: 'keyring', op: 'write', details: 'dbus down' })).toContain(
        'dbus down',
      );
      expect(ERROR_CLASS.keyring).toBe('opaque');
    });

    it('words the busy refusal so it is true for running, busy and unknown alike', () => {
      const msg = formatError({ kind: 'data_location_busy' });
      for (const part of [
        'a game or server is running',
        'another operation is still in progress',
        "couldn't check",
      ]) {
        expect(msg).toContain(part);
      }
    });
  });

  describe('withDetailTail', () => {
    beforeAll(() => locale.set('en'));

    it('returns the headline unchanged when there is no detail', () => {
      expect(withDetailTail('Headline', null)).toBe('Headline');
      expect(withDetailTail('Headline', '')).toBe('Headline');
    });

    it('appends a short detail after a colon, with no Logs hint', () => {
      expect(withDetailTail('Headline', 'boom')).toBe('Headline: boom');
    });

    it('truncates a long detail at 120 code points and appends the Logs hint', () => {
      const msg = withDetailTail('Headline', 'x'.repeat(200));
      expect(msg).toContain('x'.repeat(120));
      expect(msg).not.toContain('x'.repeat(121));
      expect(msg).toContain('… (open Logs for full text)');
    });
  });

  describe('io error truncation', () => {
    it('passes details under 120 code points through unchanged', () => {
      const msg = formatError({
        kind: 'io',
        path: 'C:/x/account.json',
        details: 'short message',
      });
      expect(msg).toBe('IO error at C:/x/account.json: short message');
    });

    it('truncates long ASCII details at 120 code points + ellipsis hint', () => {
      const longDetails = 'a'.repeat(200);
      const msg = formatError({
        kind: 'io',
        path: 'C:/x/account.json',
        details: longDetails,
      });
      expect(msg).toContain('a'.repeat(120));
      expect(msg).toContain('… (open Logs for full text)');
      expect(msg).not.toContain('a'.repeat(121));
    });

    it('does not split a surrogate pair at the 120 boundary', () => {
      // Position 119 (the 120th code point) is an emoji — its UTF-16
      // representation is a surrogate pair. UTF-16-based slice would
      // split it and leave a lone surrogate (and then the … hint), so
      // the rendered output would contain a U+FFFD replacement glyph.
      const before = 'a'.repeat(119);
      const after = 'b'.repeat(20);
      const details = `${before}🎉${after}`;
      const msg = formatError({
        kind: 'io',
        path: 'C:/x/file',
        details,
      });
      // Code-point slicing keeps the emoji intact at position 119.
      expect(msg).toContain('🎉');
      // No lone surrogate in the output — iterate by code point. A
      // code-point iteration that yields a value in [D800,DFFF] means a
      // lone surrogate slipped through. Anything outside that band
      // (including a full astral code point like U+1F389) is fine.
      for (const ch of msg) {
        const cp = ch.codePointAt(0) ?? 0;
        const isLoneSurrogate = cp >= 0xd800 && cp <= 0xdfff;
        expect(isLoneSurrogate).toBe(false);
      }
      expect(msg).not.toContain('�');
      expect(msg).toContain('… (open Logs for full text)');
    });
  });

  // A content root that is a link to a missing place (#507 refuses it). It is
  // a read refusal, not a write failure, and the Russian text must not carry
  // the old English io::Error tail.
  describe('broken-link refusal', () => {
    type BrokenLink = Extract<IpcError, { kind: 'link_target_missing' }>;
    const folder: BrokenLink = {
      kind: 'link_target_missing',
      path: 'C:\\Games\\Lucerna\\instances\\Pack\\.minecraft\\mods',
      target: 'D:\\shared\\mods',
      is_file: false,
    };
    const file: BrokenLink = {
      kind: 'link_target_missing',
      path: '/home/u/Lucerna/instances/Pack/.minecraft/options.txt',
      target: '/mnt/usb/options.txt',
      is_file: true,
    };
    const withoutPaths = (msg: string, e: BrokenLink) =>
      msg.replaceAll(e.path, '').replaceAll(e.target, '');

    it('names the link and where it points, says what to do, and blames no write', () => {
      const msg = formatError(folder);
      expect(msg).toContain(
        `${folder.path} links to the folder ${folder.target}, which is missing.`,
      );
      expect(msg).toContain('reconnect it');
      expect(msg).toContain('delete the link in the file manager');
      expect(msg).not.toMatch(/write|couldn't|I\/O|IO error/i);
      expect(ERROR_CLASS.link_target_missing).toBe('clean');
    });

    it('says it in Russian with no English outside the paths', () => {
      locale.set('ru');
      try {
        const msg = formatError(folder);
        expect(msg).toContain(
          `${folder.path} — ссылка на папку ${folder.target}, которой нет на месте.`,
        );
        expect(msg).toContain('подключите его');
        expect(msg).toContain('удалите ссылку в файловом менеджере');
        expect(withoutPaths(msg, folder)).not.toMatch(/[A-Za-z]/);
      } finally {
        locale.set('en');
      }
    });

    it('calls a file root a file, in both languages', () => {
      const en = formatError(file);
      expect(en).toContain(`links to the file ${file.target}`);
      expect(en).toContain('if the file is gone');
      expect(en).not.toContain('folder');
      locale.set('ru');
      try {
        const ru = formatError(file);
        expect(ru).toContain(`ссылка на файл ${file.target}, которого нет на месте`);
        expect(ru).toContain('если файла больше нет');
        expect(withoutPaths(ru, file)).not.toMatch(/[A-Za-z]|папк/);
      } finally {
        locale.set('en');
      }
    });
  });

  describe('level.dat refusals', () => {
    it('names the folder and the backup file', () => {
      const msg = formatError({ kind: 'world_level_dat_only_old', folder_name: 'Survival' });
      expect(msg).toContain('Survival');
      expect(msg).toContain('level.dat_old');
    });

    it('tells a lost server level.dat apart from a world never created', () => {
      expect(formatError({ kind: 'server_world_only_old' })).not.toBe(
        formatError({ kind: 'server_world_not_created' }),
      );
    });
  });
});

describe('isIpcError / describeStoreError', () => {
  beforeAll(() => locale.set('en'));

  it('accepts a typed IPC error and rejects a thrown one', () => {
    expect(isIpcError({ kind: 'server_not_running', id: 'srv-1' })).toBe(true);
    expect(isIpcError(new Error('ipc channel closed'))).toBe(false);
    expect(isIpcError(null)).toBe(false);
    expect(isIpcError('server_not_running')).toBe(false);
    // A `kind` that is not a string is not the discriminant.
    expect(isIpcError({ kind: 7 })).toBe(false);
  });

  it('formats a typed IPC error exactly as formatError does', () => {
    const e: IpcError = { kind: 'server_not_running', id: 'srv-1' };
    expect(describeStoreError(e)).toBe('This server is not running');
    expect(describeStoreError(e)).toBe(formatError(e));
  });

  it('shows a thrown Error’s message instead of formatError’s "{}"', () => {
    const thrown = new Error('ipc channel closed');
    // The defect this helper exists for: formatError falls through to its
    // `default` arm and JSON.stringify(new Error(...)) is "{}".
    expect(formatError(thrown as unknown as IpcError)).toBe('{}');
    expect(describeStoreError(thrown)).toBe('ipc channel closed');
  });

  it('stringifies a thrown non-Error rather than rendering nothing', () => {
    expect(describeStoreError('nope')).toBe('nope');
    expect(describeStoreError(null)).toBe('null');
    expect(describeStoreError(undefined)).toBe('undefined');
  });
});

describe('an unreachable data folder', () => {
  const at = (problem: Extract<IpcError, { kind: 'data_root_unreachable' }>['problem']) =>
    formatError({ kind: 'data_root_unreachable', path: '/media/usb/Lucerna', problem });

  it('says the folder is not there, and how to bring it back', () => {
    expect(at({ kind: 'missing' })).toBe(
      "Your data folder isn't there: /media/usb/Lucerna. If it is on a removable or network drive, reconnect it.",
    );
  });

  it('says a file is not a folder', () => {
    expect(at({ kind: 'not_a_folder' })).toBe('/media/usb/Lucerna is not a folder.');
  });

  it('says an emptied mount point no longer holds the data', () => {
    expect(at({ kind: 'not_a_data_root' })).toContain('no longer holds your data');
  });

  it('keeps "could not check" apart from "not there", with the OS words', () => {
    const msg = at({ kind: 'unreadable', details: 'Access is denied.' });
    expect(msg).toContain("couldn't check");
    expect(msg).toContain('Access is denied.');
    expect(msg).not.toContain("isn't there");
  });

  it('says a stalled drive did not answer in time, localised', () => {
    expect(at({ kind: 'timed_out', seconds: 15 })).toContain('did not answer within 15 s');
  });

  it('is a clean message, not an opaque one', () => {
    expect(ERROR_CLASS.data_root_unreachable).toBe('clean');
  });
});

// Settings sync (orchestrator's review of PR 2): WHICH file in words and a
// reason class, in the user's language — never the OS or parser text, which
// the backend writes to the launcher log.
describe('formatError — settings sync failures', () => {
  it('names the shared copy and a plain reason, in Russian', () => {
    locale.set('ru');
    try {
      const msg = formatError({
        kind: 'settings_sync_failed',
        sync_kind: 'servers',
        file: 'shared',
        reason: 'damaged',
      });
      expect(msg).toBe(
        'Не удалось синхронизировать список серверов перед запуском. Файл: общий список серверов. Причина: файл повреждён или обрывается.',
      );
    } finally {
      locale.set('en');
    }
  });

  it("names this instance's own file, and never shows the raw text it carries", () => {
    locale.set('ru');
    try {
      const msg = formatError({
        kind: 'settings_sync_file',
        file: 'game',
        file_kind: 'servers',
        reason: 'no_access',
        path: 'C:/i/.minecraft/servers.dat',
        details: 'Отказано в доступе. (os error 5)',
      });
      expect(msg).toContain('servers.dat этого профиля');
      expect(msg).toContain('нет доступа к файлу');
      expect(msg).not.toContain('os error');
      expect(msg).not.toContain('C:/i');
    } finally {
      locale.set('en');
    }
  });

  it('says "another error, see the log" when no file is involved', () => {
    const msg = formatError({
      kind: 'settings_sync_failed',
      sync_kind: 'history',
      file: null,
      reason: 'other',
    });
    expect(msg).toBe(
      "Couldn't sync the command history before the launch. Reason: another error, details in the launcher log.",
    );
  });
});
