<script lang="ts">
  import { onMount } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';
  import { commands } from '$lib/ipc/bindings';
  import { formatError } from '$lib/ipc/format-error';
  import type {
    FriendTarget,
    InstanceWithStatus,
    ModpackHit,
    ModpackSummary,
    ModSource,
  } from '$lib/ipc/bindings';
  import type { ModpackImportRequest } from './import-request';
  import { open as openFile } from '@tauri-apps/plugin-dialog';
  import { droppedModpack, modpacksActive, modpacksNav } from '$lib/settings/state.svelte';
  import ImportFromUrlDialog from './ImportFromUrlDialog.svelte';
  import FriendSetDialog from '$lib/friend/FriendSetDialog.svelte';
  import ImportPickerDialog from './ImportPickerDialog.svelte';
  import ImportedView from './ImportedView.svelte';
  import ModpackBrowseView from './ModpackBrowseView.svelte';
  import ModpackDetailModal from './ModpackDetailModal.svelte';
  import FileDropzone from '$lib/mods/FileDropzone.svelte';
  import SourcePicker from '$lib/mods/SourcePicker.svelte';
  import TabBar from '$lib/ui/TabBar.svelte';
  import { Icon } from '$lib/ui/icons';
  import { tooltip } from '$lib/ui/tooltip';
  import { modpackBrowseState } from './browse-state.svelte';
  import ContextualTour from '$lib/onboarding/ContextualTour.svelte';
  import { MODPACKS_STEPS } from '$lib/onboarding/contextual-tours';
  import { t } from '$lib/i18n';
  import { dataLocation } from '$lib/settings/data-location.svelte';
  import { dataRootCreateDisabledKey } from '$lib/settings/data-root-gating';

  // Top-level pane rendered inside the Modpacks modal. Owns the Browse |
  // Imported sub-tab shell (lazy-mount + CSS-hide so search / pagination /
  // filter state survive switching tabs), the pack-detail drawer, and the
  // inspect → picker step of an import. Once the user confirms the picker, the
  // actual import is handed up to the page via `onImport` — the PAGE owns the
  // op-queue store + OperationsBar strip, so the modal can be closed
  // mid-import without losing progress or the new-instance handoff.
  //
  // The picker dialog stashes the file path on the `ModpackSummary` (`._path`)
  // so the confirm step can forward it without re-inspecting.

  let {
    instances,
    onInstanceCreated,
    onListChanged,
    onImport,
    urlPrefill = null,
    urlFromExternal = false,
    onUrlConsumed,
  }: {
    instances: InstanceWithStatus[];
    onInstanceCreated: (id: string) => void;
    onListChanged?: () => void;
    onImport?: (req: ModpackImportRequest) => void;
    // A `lucerna://` link the OS handed us (or a shortcut of the same shape):
    // non-null opens the import-from-URL dialog pre-filled. The page clears it
    // via `onUrlConsumed` so re-opening the modal can't resurrect a stale link.
    urlPrefill?: string | null;
    urlFromExternal?: boolean;
    onUrlConsumed?: () => void;
  } = $props();

  type SubTab = 'browse' | 'imported';
  let activeSub = $state<SubTab>('browse');
  // Lazy-mount + CSS-hide: only render a sub-tab once it's been
  // activated; once mounted keep it in the DOM so search results,
  // pagination, filter state etc. survive switching back and forth.
  let browseEverActive = $state(true);
  let importedEverActive = $state(false);
  // No pack imported yet (the Imported list reports it): while that list shows, the strip gives
  // way to its full drop area.
  let importedEmpty = $state(false);
  $effect(() => {
    if (activeSub === 'browse') browseEverActive = true;
    if (activeSub === 'imported') importedEverActive = true;
  });

  // When the Overview indicator requests a pack drawer, switch to the
  // Imported sub-tab so ImportedView (which opens the drawer) is mounted.
  $effect(() => {
    if (modpacksNav.value !== null) {
      activeSub = 'imported';
      importedEverActive = true;
    }
  });

  // A modpack dropped on the Modpacks view arrives via the droppedModpack rune (routed by the
  // window drop router). Consume and reset immediately. A drag-drop import has no Browse-flow
  // context, so clear any stale hints first.
  $effect(() => {
    const v = droppedModpack.value;
    if (v !== null) {
      droppedModpack.value = null;
      if (dataLocation.fellBack) return;
      resetHints();
      void inspect(v);
    }
  });

  // While this view is up it owns every OS file drop (DESIGN.md §14): the app's single window
  // drop router hands it the pack and routes nothing to the tab under the modal, whose drop box
  // stays dark. It has no listener of its own — Tauri gives every listener the same event, so a
  // second one took the same drop again (a .zip landed here AND in the Add-ons tab underneath).
  onMount(() => {
    modpacksActive.value = true;
    return () => {
      modpacksActive.value = false;
    };
  });

  // §7 fallback gating: importing a modpack creates a new instance, which
  // would write it into the wrong (temporary default) root while the
  // configured data root is unavailable. See data-root-gating.ts.
  const importDisabledReason = $derived.by(() => {
    const key = dataRootCreateDisabledKey(dataLocation.fellBack);
    return key === null ? null : $t(key);
  });

  async function importFromFile() {
    // Belt-and-braces: the entry points are also disabled via
    // importDisabledReason, but guard the actual action too.
    if (dataLocation.fellBack) return;
    const r = await openFile({
      multiple: false,
      filters: [{ name: $t('common.fileFilter.modpack'), extensions: ['mrpack', 'zip'] }],
    });
    if (typeof r === 'string') {
      resetHints();
      void inspect(r);
    }
  }

  // Picker / progress / drawer state machine.
  let summary = $state<ModpackSummary | null>(null);
  let error = $state<string | null>(null);
  // A friend's file whose set is already here: it updates that instance, unless
  // the user wants a separate one, which goes on to the picker.
  let friendSet = $state<{
    path: string;
    summary: ModpackSummary;
    targets: FriendTarget[];
    unreadable: string[];
  } | null>(null);
  // Instances that could not be checked: the picker below may make a second copy.
  let friendUnreadable = $state<string[]>([]);
  let drawerHit = $state<ModpackHit | null>(null);
  // MC version filter the user had in the toolbar when they clicked the
  // card. Null = no filter → drawer lists every version of the pack.
  // Set = drawer only shows versions matching that MC, so the visible
  // list reflects the filtered grid the user came from.
  let drawerMcFilter = $state<string | null>(null);

  // Hint params for `modpack_import`. Set when the user lands here from
  // the Modrinth Browse flow (so the new instance gets `mrpack_project_id`
  // + `mrpack_source = 'modrinth'` stamped onto it without a second API
  // hop on the Rust side). Drag-drop imports keep these null and the
  // orchestrator falls back to the version-id auto-lookup added in P1.
  let hintProjectId = $state<string | null>(null);
  let hintSource = $state<ModSource | null>(null);
  // Modrinth version id of the picked version (Browse flow). Threaded to
  // `modpack_import` so the new instance stores `mrpack_version_id` — the
  // stable identifier the update flow compares against.
  let hintVersionId = $state<string | null>(null);

  async function inspect(path: string) {
    error = null;
    friendUnreadable = [];
    try {
      const r = await commands.modpackInspect(path);
      if (r.status === 'ok') {
        // Stash the path on the summary so confirmImport can use it
        // without re-prompting the user.
        const read = { ...r.data, _path: path } as ModpackSummary & { _path: string };
        if (r.data.share) {
          const found = await commands.friendFindTargets(path);
          if (found.status === 'error') {
            error = formatError(found.error);
            return;
          }
          const { targets, unreadable } = found.data;
          if (targets.length > 0) {
            friendSet = { path, summary: read, targets, unreadable };
            return;
          }
          friendUnreadable = unreadable;
        }
        summary = read;
      } else {
        error = formatError(r.error);
      }
    } catch (e) {
      // A thrown/rejected invoke (e.g. a backend panic) must not vanish —
      // surface it so the user sees why the picker never opened.
      error = e instanceof Error ? e.message : String(e);
    }
  }

  function resetHints() {
    hintProjectId = null;
    hintSource = null;
    hintVersionId = null;
  }

  // ── Import from URL ──────────────────────────────────────────────────────
  // Resolving a link only fetches metadata; the resolved pack is handed to the
  // SAME detail modal → picker → import path the Browse flow uses, so a link
  // cannot install anything without the user's explicit confirmation.
  let urlDialogOpen = $state(false);
  // Local copies read once when the dialog opens, so clearing the page's prefill
  // (via onUrlConsumed) cannot yank the text out from under the user mid-edit.
  let urlDialogPrefill = $state('');
  let urlDialogExternal = $state(false);
  // Version the link named, highlighted in the detail modal's version list.
  let drawerHighlightVersion = $state<string | null>(null);

  // An inbound link arrives while the modal may already be open: open the URL
  // dialog and immediately tell the page the link was taken.
  $effect(() => {
    if (urlPrefill === null) return;
    urlDialogPrefill = urlPrefill;
    urlDialogExternal = urlFromExternal;
    urlDialogOpen = true;
    onUrlConsumed?.();
  });

  function openUrlDialog() {
    urlDialogPrefill = '';
    urlDialogExternal = false;
    urlDialogOpen = true;
  }

  // Per-card busy for the browse quick-install (resolve latest + download).
  // SvelteSet so two cards installing in parallel don't clobber each other.
  const quickInstalling = new SvelteSet<string>();

  // Quick-install = the detail modal's recommended-version install, surfaced on
  // the browse card. Resolve the latest version exactly like the modal (newest
  // visible version, honouring the active MC filter) and reuse the existing
  // fetch → inspect → ImportPickerDialog flow — nothing about the import is
  // reinvented, so the transparency review still runs. Any failure (no matching
  // version, network/decode error, or distribution blocked) falls back to
  // opening the detail modal, which surfaces the version list or the
  // "Open on CurseForge" body.
  async function quickInstall(hit: ModpackHit, mc: string | null) {
    const openModal = () => {
      drawerHit = hit;
      drawerMcFilter = mc;
    };
    if (dataLocation.fellBack) return;
    if (hit.distribution_allowed === false) {
      openModal();
      return;
    }
    quickInstalling.add(hit.project_id);
    try {
      const v = await commands.modpackGetVersions(hit.source, hit.project_id);
      if (v.status !== 'ok') {
        openModal();
        return;
      }
      const visible = mc ? v.data.filter((x) => x.game_versions.includes(mc)) : v.data;
      // Backend returns versions newest-first; [0] is the recommended pick.
      const recommended = visible[0];
      if (!recommended) {
        openModal();
        return;
      }
      const r = await commands.modpackFetchToTemp(hit.source, hit.project_id, recommended.id);
      if (r.status === 'ok') {
        hintProjectId = hit.project_id;
        hintSource = hit.source;
        hintVersionId = recommended.id;
        await inspect(r.data);
      } else {
        // distribution disabled or any other fetch error → let the modal handle it.
        openModal();
      }
    } catch {
      openModal();
    } finally {
      quickInstalling.delete(hit.project_id);
    }
  }

  // The user confirmed the picker. Hand the import request up to the page
  // (which owns the op-queue store + OperationsBar strip) and clear the
  // local picker state. Synchronous — ModpacksTab no longer awaits the import,
  // so closing the modal here is harmless.
  function confirmImport(selectedShas: string[]) {
    if (!summary) return;
    if (dataLocation.fellBack) return;
    const path = (summary as ModpackSummary & { _path: string })._path;
    // Read before the null below — `summary` is the only place the pack's own
    // name exists, and the page that titles the task never sees it.
    const displayName = summary.name;
    summary = null;
    onImport?.({
      path,
      selectedShas,
      displayName,
      projectId: hintProjectId,
      source: hintSource,
      versionId: hintVersionId,
    });
    resetHints();
  }
</script>

<div class="flex flex-col h-full">
  <!-- Second level: Browse | Imported sub-tabs, with the Source context switch
       pinned right — mirrors the Add-ons tab's sub-tab row. Source is a context
       switch (which catalogue), not a narrowing filter, so it lives here rather
       than in the filter toolbar below. -->
  <div
    class="border-b flex items-center justify-between gap-1 px-3 bg-surface"
    data-tour-ctx="modpacks-tabs"
  >
    <TabBar
      tabs={[
        { id: 'browse', label: $t('modpacks.tab.browse') },
        { id: 'imported', label: $t('modpacks.tab.imported') },
      ]}
      active={activeSub}
      onChange={(id) => (activeSub = id as SubTab)}
    />
    <SourcePicker
      value={modpackBrowseState.source}
      allowFtb={true}
      allowAtlauncher={true}
      onChange={(v) => (modpackBrowseState.source = v)}
    />
  </div>

  <!-- The strip's drag overlay covers this box — the strip and the content under it (DESIGN.md
       §14). An empty Imported list holds the full drop area instead of the strip. -->
  <div class="relative flex-1 min-h-0 flex flex-col">
    <div class="px-4 pt-3" data-tour-ctx="modpacks-dropzone">
      {#if !(activeSub === 'imported' && importedEmpty)}
        <FileDropzone
          variant="strip"
          target="modpack"
          label={$t('modpacks.tab.dropzoneLabel')}
          disabled={importDisabledReason !== null}
          disabledLabel={importDisabledReason ?? undefined}
          dragLabel={$t('modpacks.tab.dropzoneDrag')}
          onClick={importFromFile}
        />
      {/if}
      <div class="mt-2 flex justify-end">
        <!--
        Disabled-reason tooltip (§5): a disabled <button> fires no pointer
        events, so the reason rides a wrapping <span>, and `describe: false`
        marks it supplementary rather than the button's accessible name. The
        span is focusable only while the button is disabled, so the reason is
        reachable by keyboard — which the native `title=` this replaces never
        was. Same shape as WorldDatapacks.svelte.
      -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <span
          class="inline-flex"
          tabindex={importDisabledReason !== null ? 0 : undefined}
          use:tooltip={{ text: importDisabledReason ?? '', describe: false }}
        >
          <button
            type="button"
            class="btn-ghost btn-sm inline-flex items-center gap-1.5"
            disabled={importDisabledReason !== null}
            onclick={openUrlDialog}
            data-testid="modpacks-import-from-url"
          >
            <Icon name="externalLink" size={14} />
            {$t('modpacks.tab.importFromUrl')}
          </button>
        </span>
      </div>
    </div>

    <ContextualTour id="modpacks" steps={MODPACKS_STEPS} />

    <!-- Reserved scrollbar gutter: the browser reloads its list on every query,
         and a shorter list must not move the page sideways (DESIGN.md §14). -->
    <div class="flex-1 overflow-y-auto [scrollbar-gutter:stable]">
      {#if error}
        <div class="m-4 p-3 bg-danger-bg border border-danger rounded text-sm text-danger">
          {error}
        </div>
      {/if}

      {#if friendUnreadable.length > 0}
        <p
          class="m-4 p-3 bg-warning-bg border border-warning-text/30 rounded text-sm text-warning-text"
          data-testid="friend-unreadable"
        >
          {$t('friend.update.unreadable', { names: friendUnreadable.join(', ') })}
        </p>
      {/if}

      {#if browseEverActive}
        <div class:hidden={activeSub !== 'browse'}>
          <ModpackBrowseView
            onPickHit={(h, mc) => {
              drawerHit = h;
              drawerMcFilter = mc;
            }}
            onQuickInstall={quickInstall}
            installingIds={quickInstalling}
            quickInstallDisabledReason={importDisabledReason}
          />
        </div>
      {/if}
      {#if importedEverActive}
        <div class:hidden={activeSub !== 'imported'}>
          <ImportedView
            {instances}
            onPick={onInstanceCreated}
            {onListChanged}
            emptyDropzone={activeSub === 'imported' ? importedDropzone : undefined}
            onEmptyChange={(e) => (importedEmpty = e)}
          />
        </div>
      {/if}
    </div>
  </div>
</div>

<!-- The empty Imported list's full drop area (DESIGN.md §14), handed over only while that list
     shows, so the hidden list never holds a second one. -->
{#snippet importedDropzone()}
  <FileDropzone
    target="modpack"
    label={$t('modpacks.tab.dropzoneLabel')}
    disabled={importDisabledReason !== null}
    disabledLabel={importDisabledReason ?? undefined}
    dragLabel={$t('modpacks.tab.dropzoneDrag')}
    onClick={importFromFile}
  />
{/snippet}

{#if summary}
  <ImportPickerDialog {summary} onCancel={() => (summary = null)} onConfirm={confirmImport} />
{/if}

{#if friendSet}
  {@const set = friendSet}
  <FriendSetDialog
    path={set.path}
    targets={set.targets}
    unreadable={set.unreadable}
    onCancel={() => (friendSet = null)}
    onSeparate={() => {
      summary = set.summary;
      friendSet = null;
    }}
    onUpdated={(id) => {
      friendSet = null;
      onListChanged?.();
      onInstanceCreated(id);
    }}
  />
{/if}

{#if urlDialogOpen}
  <ImportFromUrlDialog
    prefill={urlDialogPrefill}
    fromExternal={urlDialogExternal}
    onCancel={() => (urlDialogOpen = false)}
    onResolved={(hit, versionId) => {
      urlDialogOpen = false;
      // Straight into the existing detail modal: the user still picks a version
      // and confirms the file selection before anything is installed.
      drawerHit = hit;
      drawerMcFilter = null;
      drawerHighlightVersion = versionId;
    }}
  />
{/if}

{#if drawerHit}
  <ModpackDetailModal
    hit={drawerHit}
    mcFilter={drawerMcFilter}
    initialTab={drawerHighlightVersion ? 'versions' : 'overview'}
    highlightVersionId={drawerHighlightVersion}
    onClose={() => {
      drawerHit = null;
      drawerHighlightVersion = null;
    }}
    onInstall={(p, vid) => {
      // Stash the Modrinth project_id + version id so confirmImport can
      // pass them through to `modpack_import`. The orchestrator uses them
      // to populate `mrpack_project_id` / `mrpack_source` /
      // `mrpack_version_id` on the new instance without re-querying.
      hintProjectId = drawerHit?.project_id ?? null;
      hintSource = drawerHit?.source ?? null;
      hintVersionId = vid;
      drawerHit = null;
      drawerHighlightVersion = null;
      void inspect(p);
    }}
  />
{/if}
