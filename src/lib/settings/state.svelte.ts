import { tick } from 'svelte';
import type { ContentKind, ModSource } from '$lib/ipc/bindings';
import type { DropTarget } from '$lib/layout/drop-router';
import type { Granularity, SortDir } from '$lib/screenshots/screenshots-view';
import { SETTINGS_SEARCH, type SettingsAnchor } from './search-index';

// Cross-component state for opening the Settings modal at a specific tab.
//
// Pattern: a `.svelte.ts` module exporting a `$state(...)` rune is the
// v0.5.0 sub-3 way to share writable reactive state across unrelated
// components without a context tree. ModBrowseView writes
// `settingsOpen.value = { tab: 'integrations' }`; the SettingsModal reads
// the same value to know whether to mount and which section to focus.

export type SettingsTab =
  | 'appearance'
  | 'game'
  | 'integrations'
  | 'privacy'
  | 'storage'
  | 'updates'
  | 'help'
  | 'about';

export const settingsOpen = $state<{ value: { tab: SettingsTab } | null }>({
  value: null,
});

// Which settings control the Settings modal should scroll to and flash. Set by
// the in-modal search when the user picks a result; consumed by SettingsField
// (which wraps each searchable control) via the fieldFlash action. Mirrors the
// manage-focus.ts + focusField flow used by the instance Settings tab. `null` = no
// pending jump.
export const settingsSearchFocus = $state<{ value: SettingsAnchor | null }>({ value: null });

/**
 * Open Settings at the section that owns `anchor` and flash that control — the same sequence
 * SettingsModal's search uses, for callers outside the modal (the recovery-session banner). Clears
 * the rune FIRST: HelpPanel closes the modal without clearing it, and a SettingsField flashes only
 * on the null → anchor edge, so a stale anchor would otherwise neither flash nor scroll. The tab
 * comes from the search index, so a mis-paired (tab, anchor) cannot be written.
 */
export async function openSettingsAt(anchor: SettingsAnchor): Promise<void> {
  settingsSearchFocus.value = null;
  settingsOpen.value = { tab: SETTINGS_SEARCH[anchor].tab };
  // Let the section's panel mount before pointing at one of its fields.
  await tick();
  settingsSearchFocus.value = anchor;
}

/**
 * A jump asked for from INSIDE the open Settings modal (a Change on the Privacy
 * page, the About pointer). SettingsModal answers it like a search result — tab,
 * flash, "Jumped to …" — and the anchor's SettingsField also takes keyboard
 * focus: the link that asked unmounts with its panel, so focus would otherwise
 * drop to <body>. Consumed on delivery; dropped by a tab change and by close.
 */
export const settingsJumpFocus = $state<{ value: SettingsAnchor | null }>({ value: null });

/**
 * Jump to a setting from inside the open Settings modal. `openSettingsAt` is
 * for callers outside it (they have no focus to lose).
 */
export function jumpInSettings(anchor: SettingsAnchor): void {
  settingsJumpFocus.value = anchor;
}

/**
 * The one way to close Settings. Clears any pending jump with it: a stale
 * anchor would flash on the next open for no reason.
 */
export function closeSettings(): void {
  settingsSearchFocus.value = null;
  settingsJumpFocus.value = null;
  settingsOpen.value = null;
}

// Tick that increments whenever the CurseForge API key changes (saved
// or cleared). Watchers that gate UI on the key's existence — e.g.
// ModBrowseView's CurseForge banner — read this rune to know when to
// re-poll mods_get_curseforge_key_status. Lets the key form in
// Settings notify the rest of the UI without prop drilling.
export const cfKeyVersion = $state<{ value: number }>({ value: 0 });

// Cross-component navigation into the Mod browser tab. The Overview
// "Installed mods" link sets this; MainTabs flips to mod_browser and
// ModBrowserTab honours the requested sub-view, then resets the rune
// to null so subsequent in-tab clicks don't get hijacked.
// `filter` deep-links a status view of the Installed list. The Overview's
// attention item sets it to «Проблемы» (`issues`, the one problem view —
// «Несовместимые» was folded into it): navigating to 140 unfiltered rows left
// the user with no way to tell WHICH mods the warning meant.
// `query` opens the catalogue of mods with this search (a mod a server named
// that Lucerna could not find for sure).
export type ModBrowserNav = {
  view: 'browse' | 'installed';
  filter?: 'issues';
  query?: string;
  /** Installed: show this mod's row (the result of a mod search). */
  locate?: { sha1: string; name: string };
};
export const modBrowserNav = $state<{ value: ModBrowserNav | null }>({ value: null });

// Deep-link request to open a specific project's detail modal in the Mod
// browser. The Add-ons → Shaders loader hint sets this to open Iris: it flips
// the Add-ons tab to the Mods segment (which re-keys ModBrowseView) and the
// freshly-mounted mod browser consumes the rune, opens the detail modal, and
// resets it to null. Mirrors `modBrowserNav`. The consumer guards on `isMod`
// + a source match so the about-to-unmount shader browser never steals it.
export type ModBrowseOpenProject = { source: ModSource; projectId: string };
export const modBrowseOpenProject = $state<{ value: ModBrowseOpenProject | null }>({
  value: null,
});

// Cross-component navigation into the Modpacks tab's imported-pack
// drawer. The Overview "missing mods" indicator sets this; MainTabs
// flips to the Modpacks tab, ModpacksTab flips to its Imported sub-tab,
// and ImportedView opens the drawer for the named instance, then
// resets the rune. Mirrors `modBrowserNav`.
//
// `openSwitch` goes one step further and opens that drawer's version-switch
// dialog, its Minecraft filter set to `mcFilter` (and its loader filter to
// `loaderFilter`, when the source lists loaders) — the migration dialog's
// "pick another modpack version" lands the user on the versions that fit.
export type ModpacksNavSwitch = { mcFilter: string; loaderFilter?: string };
export type ModpacksNav = {
  openDrawerForInstance: string;
  openSwitch?: ModpacksNavSwitch;
};
export const modpacksNav = $state<{ value: ModpacksNav | null }>({ value: null });

// Files dropped onto the Mods tab, routed here by the app's single
// window-level drag-drop listener (`listenForFileDrops`). Absolute `.jar`
// paths. AddonsTab consumes this and resets it to null. Mirrors `modBrowserNav`.
export const droppedMods = $state<{ value: string[] | null }>({ value: null });
// Files dropped while the Finish-install dialog is up, routed here by the window drop router. The
// dialog consumes this and resets it. Mirrors `droppedMods`.
export const droppedManualDownloads = $state<{ value: string[] | null }>({ value: null });
// A modpack file (`.mrpack`/`.zip`) dropped while the Modpacks modal is open,
// routed here by the window drop router. ModpacksTab consumes this and resets it.
export const droppedModpack = $state<{ value: string | null }>({ value: null });

// The Add-ons tab's currently active content kind, published so the window
// drop router can route by kind: a `.jar` drop only makes sense on the Mods
// segment, a `.zip` drop on the Resource-pack/Shader segments. AddonsTab
// writes this on mount + kind change and resets it to 'mod' on destroy.
export const addonsKind = $state<{ value: ContentKind }>({ value: 'mod' });

// Local `.zip` files dropped onto the Add-ons tab while a Resource-pack or
// Shader segment is active, routed here by the window drop router. AddonsTab
// consumes this (guarding that `kind` still matches its active segment) and
// resets it to null. Mirrors `droppedMods`.
export const droppedAssets = $state<{ value: { kind: ContentKind; paths: string[] } | null }>({
  value: null,
});

// Paths (a `.zip` or a world folder) dropped onto the Worlds tab, routed here
// by the window drop router. WorldsTab consumes this and resets it to null.
// Mirrors `droppedMods`.
export const droppedWorld = $state<{ value: string[] | null }>({ value: null });

// MainTabs' active tab, mirrored for the window drop router in +page.svelte
// (the router must know whether the client is on Add-ons or Worlds). Null
// while MainTabs is not mounted — compact mode unmounts the whole content
// column, and a tab left behind here would route a drop into a list nobody
// consumes (same lifecycle contract as `addonsKind` below).
export const clientActiveTab = $state<{ value: string | null }>({ value: null });

// ── Servers-mode add-ons drop routing ────────────────────────────────────────
// The content kind currently shown by the servers Add-ons tab ('mod' |
// 'plugin' | 'datapack'), mirrored by ServerAddonsTab while it is mounted and
// reset to null on destroy so a stale kind never poisons a future drop
// (same lifecycle contract as addonsKind above). Read by the window-level
// drop router in +page.svelte.
export type ServerAddonsKind = 'mod' | 'plugin' | 'datapack';
export const serverAddonsKind = $state<{ value: ServerAddonsKind | null }>({ value: null });

// Files dropped while servers mode is active and the Add-ons tab is shown;
// consumed (and cleared back to null) by the matching Add-ons pane. Distinct
// from droppedServer below, which is the server-IMPORT zip drop.
export const droppedServerContent = $state<{
  value: { kind: ServerAddonsKind; paths: string[] } | null;
}>({ value: null });

// A server import source — a `.zip` or a server folder — dropped onto the open
// Server-import view, routed here by the window drop router; the view consumes
// it. Mirrors `droppedWorld`.
export const droppedServer = $state<{ value: string[] | null }>({ value: null });

// Surfaces that own every OS file drop while they are mounted (DESIGN.md §14),
// read by the window drop router — so a drop is never ALSO routed into the tab
// underneath, and only the owner's drop box lights up:
//  - the Server-import view, in servers mode only: the servers panel stays
//    mounted, hidden, in client mode, and there it owns nothing;
//  - the Modpacks view (the Modpacks modal's body), which covers everything.
export const serverImportActive = $state<{ value: boolean }>({ value: false });
export const modpacksActive = $state<{ value: boolean }>({ value: false });

// The OS file drag over the window, as the window drop router sees it: set on
// the drag's `enter`, cleared on `leave` (the drag left the window or was
// cancelled) and `drop`. FileDropzone lights up only when it is `target`, the
// box that takes the drop (null: nothing on screen takes files) — with the
// promise to add when `adds` (some of the files fit), and `notes` saying why
// the others would stay behind: all of them when nothing fits. Null while
// nothing is dragged.
export type DropPreview = {
  target: DropTarget | null;
  adds: boolean;
  notes: string[];
};
export const dropPreview = $state<{ value: DropPreview | null }>({ value: null });

// Bumped whenever a resource pack / shader is installed or uninstalled, so the
// Browse badges and the Installed-assets list stay in sync (assets have no
// Tauri events like mods do). Consumers read `.value` inside an $effect to
// refetch; producers call the bump after a successful install/uninstall.
// Producers must bump ONLY in action handlers — never inside a fetch effect,
// or the refetch would re-bump and loop.
export const assetsChanged = $state<{ value: number }>({ value: 0 });

// The datapack sibling of `assetsChanged`, deliberately SEPARATE: sharing one
// signal would make every datapack install re-fetch the resource-pack and
// shader lists (and vice versa). Same contract — bump only in action handlers,
// read only inside fetch effects.
export const datapacksChanged = $state<{ value: number }>({ value: 0 });

// Bumped when an action rewrote an instance record (its Minecraft version or
// loader) from a surface that does not own the instance list — today the MC
// migration dialog's pack restore, reachable from both Manage and the Installed
// view. The page reads it inside an $effect and refetches the list, so the
// sidebar, Overview and the Install prompt stop showing the old platform. Same
// contract as `assetsChanged`: bump only in action handlers.
export const instancesChanged = $state<{ value: number }>({ value: 0 });

// Mojang's Minecraft version list — fetched once at app startup
// (+page.svelte onMount) and consumed by both the McVersionCombobox in
// the mod / modpack browsers and the Settings tab's version picker.
// Stored in a rune so the leaf components don't need a 3+ level prop
// drill through MainTabs / ModpacksTab. Empty until startup fetch
// completes; combobox shows just the "Any version" entry until then.
import type { VersionEntry } from '$lib/ipc/bindings';
export const mcVersions = $state<{ value: VersionEntry[] }>({ value: [] });

// Screenshot browsing preferences, shared by the instance tab and the gallery
// so switching instances does not silently reset the user's choice. Session
// scope on purpose: a restart returns to days + newest-first, and persisting
// two view toggles is not worth a Rust settings-schema field + migration.
export const screenshotGranularity = $state<{ value: Granularity }>({ value: 'day' });
export const screenshotSortDir = $state<{ value: SortDir }>({ value: 'newest' });
