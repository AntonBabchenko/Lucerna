//! Clone an existing instance into a new one (same MC version + loader).
//!
//! Reuses the launcher-import pipeline's copy primitives ([`copy_category`],
//! [`ContentCategory`]) for the `.minecraft` content. Mods — together with the
//! installed-mods registry — and the custom icon always travel with the clone,
//! so the copy is immediately manageable (update checks, enable/disable,
//! dependency graph) without a re-enrich pass; everything else is opt-in via
//! [`CloneOptions`]. The source instance is opened read-only.
//!
//! Unlike the launcher import (best-effort categories), every copy failure
//! here is fatal and rolls the clone back: a clone is a cheap local operation
//! the user can retry instantly, and a silently partial copy (half the saves)
//! is worse than an honest error.

use std::path::Path;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{Error, Result};
use crate::instances::import::model::ContentCategory;
use crate::instances::import::pipeline::copy_category;
use crate::instances::schema::{InstanceFile, InstanceWithStatus};

/// What to copy beyond the always-copied set (mods + registry + icon).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
pub struct CloneOptions {
    pub saves: bool,
    /// Instance settings: `max_heap_mb`, `min_heap_mb`, `extra_jvm_args`,
    /// `java` (a local path, still valid: a clone stays on this machine).
    pub settings: bool,
    /// `resourcepacks/` + `shaderpacks/` under one checkbox.
    pub packs: bool,
    pub config: bool,
    pub options_txt: bool,
    pub playtime: bool,
    /// Mod data (maps, schematics, replays, LOD): every `instances::transfer`
    /// catalog item the source has, whole trees.
    #[serde(default)]
    pub mod_data: bool,
}

/// What a clone is copying, for its progress row: a content category, or the
/// mod data (`instances::transfer`), which is not one.
#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CloneStep {
    Mods,
    Config,
    Saves,
    ResourcePacks,
    Shaderpacks,
    OptionsTxt,
    ModData,
}

impl From<ContentCategory> for CloneStep {
    fn from(c: ContentCategory) -> Self {
        match c {
            ContentCategory::Mods => Self::Mods,
            ContentCategory::Config => Self::Config,
            ContentCategory::Saves => Self::Saves,
            ContentCategory::ResourcePacks => Self::ResourcePacks,
            ContentCategory::Shaderpacks => Self::Shaderpacks,
            ContentCategory::OptionsTxt => Self::OptionsTxt,
        }
    }
}

/// Per-step copy progress streamed to the UI (same counts shape the launcher
/// import emits).
#[derive(Debug, Clone, Serialize, Type)]
pub struct CloneProgress {
    pub step: CloneStep,
    pub current: u32,
    pub total: u32,
}

/// Build the clone's `instance.json` record from the source's.
///
/// Always carried: MC version, loader (+version), all `mrpack_*` provenance (a
/// clone of a pack instance IS that pack — the update flow keeps working) and
/// `imported_from` (content provenance stays true for the copy). Settings are
/// gated on `copy_settings`; when off the clone gets the same defaults as a
/// freshly created instance. Never carried: `integrity` (the clone has not
/// been verified), `handled_log_sig` (no logs are copied) and
/// `created_from_server` (the origin server keeps exactly one canonical
/// client instance).
pub fn cloned_instance_file(
    src: &InstanceFile,
    id: String,
    name: String,
    now_ms: f64,
    copy_settings: bool,
    default_heap_mb: u32,
) -> InstanceFile {
    InstanceFile {
        id,
        // A fresh uid, NOT the source's: two instances sharing one uid would make
        // `--launch <uid>` ambiguous and a shortcut could open the wrong clone.
        uid: Some(crate::instances::ids::new_id()),
        name,
        mc_version: src.mc_version.clone(),
        loader: src.loader,
        loader_version: src.loader_version.clone(),
        max_heap_mb: if copy_settings {
            src.max_heap_mb
        } else {
            default_heap_mb
        },
        min_heap_mb: if copy_settings { src.min_heap_mb } else { None },
        extra_jvm_args: if copy_settings {
            src.extra_jvm_args.clone()
        } else {
            String::new()
        },
        created_unix_ms: now_ms,
        mrpack_name: src.mrpack_name.clone(),
        mrpack_version: src.mrpack_version.clone(),
        mrpack_project_id: src.mrpack_project_id.clone(),
        mrpack_source: src.mrpack_source,
        mrpack_summary: src.mrpack_summary.clone(),
        mrpack_version_id: src.mrpack_version_id.clone(),
        integrity: None,
        imported_from: src.imported_from.clone(),
        created_from_server: None,
        handled_log_sig: None,
        java: if copy_settings {
            src.java.clone()
        } else {
            None
        },
        // The user's choice for the source, whose folders it names. The dialog
        // says that the copy starts without it.
        file_access: None,
    }
}

/// Copy the source instance's content into the freshly-reserved clone dir.
/// Missing *source* dirs/files are fine (nothing to copy); any actual copy
/// failure is fatal — the caller rolls the whole clone back.
pub fn copy_clone_content(
    src_root: &Path,
    dst_root: &Path,
    options: &CloneOptions,
    progress: &mut dyn FnMut(CloneStep, u32, u32),
) -> Result<()> {
    let src_mc = src_root.join(".minecraft");
    let dst_mc = dst_root.join(".minecraft");

    // Mods always travel with the clone, along with the installed-mods
    // registry, so the copy stays manageable without a rehash/re-enrich pass
    // (the registry reconciles against `mods/` on every read by design).
    copy_category(&src_mc, &dst_mc, ContentCategory::Mods, &mut |cur, tot| {
        progress(ContentCategory::Mods.into(), cur, tot)
    })?;
    // Ready-to-run files no one vouches for: a mod of a source with limited file
    // access may have written them, and the clone starts without the limit.
    // The loader makes them anew.
    let cache = dst_mc
        .join("mods")
        .join(crate::isolation::plan::CONNECTOR_CACHE);
    match std::fs::remove_dir_all(&cache) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io(cache.display().to_string(), e)),
    }
    copy_meta_file(
        &crate::mods::installed::registry_path(src_root),
        &crate::mods::installed::registry_path(dst_root),
    )?;
    // The user's mod groups describe those same jars.
    copy_meta_file(
        &crate::mods::groups::groups_path(src_root),
        &crate::mods::groups::groups_path(dst_root),
    )?;

    let mut selected: Vec<ContentCategory> = Vec::new();
    if options.saves {
        selected.push(ContentCategory::Saves);
    }
    if options.config {
        selected.push(ContentCategory::Config);
    }
    if options.packs {
        selected.push(ContentCategory::ResourcePacks);
        selected.push(ContentCategory::Shaderpacks);
    }
    if options.options_txt {
        selected.push(ContentCategory::OptionsTxt);
    }
    for cat in selected {
        copy_category(&src_mc, &dst_mc, cat, &mut |cur, tot| {
            progress(cat.into(), cur, tot)
        })?;
    }

    if options.packs {
        // The pack lists reconcile with their folder (#505); without its
        // registry a pack installed from Add-ons shows on the clone as a
        // manual row — no icon, no update checks.
        copy_meta_file(
            &crate::mods::assets::registry_path(src_root),
            &crate::mods::assets::registry_path(dst_root),
        )?;
    }
    if options.mod_data {
        crate::instances::transfer::copy_for_clone(&src_mc, &dst_mc, &mut |cur, tot| {
            progress(CloneStep::ModData, cur, tot)
        })?;
    }

    // The custom picture always travels with the clone.
    copy_meta_file(&src_root.join("icon.png"), &dst_root.join("icon.png"))?;

    // Datapacks: the library dir and its registry both live at the instance
    // root, outside .minecraft/, so ContentCategory does not reach them. Tied
    // to `saves` because a datapack library without its worlds is inert.
    if options.saves {
        copy_dir_recursive(
            &crate::datapacks::library_dir_at(src_root),
            &crate::datapacks::library_dir_at(dst_root),
        )?;
        copy_meta_file(
            &crate::datapacks::registry_path_at(src_root),
            &crate::datapacks::registry_path_at(dst_root),
        )?;
    }

    if options.playtime {
        copy_meta_file(
            &crate::playtime::playtime_path(src_root),
            &crate::playtime::playtime_path(dst_root),
        )?;
    }
    Ok(())
}

/// Copy a single optional metadata file. A missing source is fine; one that
/// cannot be read, or links to a missing file, is an error, as is a failed
/// copy — all fatal (the caller rolls back the whole clone).
fn copy_meta_file(src: &Path, dst: &Path) -> Result<()> {
    if !crate::content_root::has_content(src, crate::content_root::Expect::File)? {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent.display().to_string(), e))?;
    }
    std::fs::copy(src, dst).map_err(|e| Error::io(dst.display().to_string(), e))?;
    Ok(())
}

/// Recursively copy every file under `src` into the matching relative path
/// under `dst`. A missing `src` is fine (nothing to copy); one that cannot be
/// read, or links to a missing folder, is an error, and any copy failure is
/// fatal, matching every other copy in this module.
///
/// Reuses [`pipeline::collect_files`]'s enumeration — the same "list every
/// real file under a tree" recursion [`copy_category`] already delegates to
/// for `.minecraft`-relative categories — rather than adding a second
/// implementation. The datapack library lives at the instance root, outside
/// `.minecraft/`, so it cannot go through `copy_category`/`ContentCategory`
/// itself (see `copy_clone_content`'s datapacks comment).
///
/// This always produces independent physical copies, never hardlinks — the
/// same choice `copy_category` and every other copy in this module already
/// make for mods, saves, resourcepacks, and so on. A source instance's
/// library file may itself be hardlinked to one or more of its own worlds'
/// `datapacks/` copies (see `datapacks::world_link`), but a plain byte copy
/// never extends that sharing across the clone boundary: if the clone's
/// library file and the source's shared an inode, a write through either
/// instance's name would change bytes the other instance reads too, which
/// breaks the isolation a clone promises.
///
/// The trade-off: inside the CLONE itself, the copied library file and the
/// copied world file(s) that used to be hardlinked to it (via the separate
/// `ContentCategory::Saves` copy, also a plain byte copy) end up as
/// independent files with identical bytes rather than re-linked to each
/// other. That is a real loss of the space-saving invariant, but not a
/// correctness one: nothing in `datapacks::world_link` or `level_dat` reads
/// inode identity — enabled/disabled/orphaned state comes from file
/// existence plus `level.dat`, exactly as if every entry had been placed via
/// `Placement::Copied`, which the design already treats as a fully supported
/// outcome (see `mods::store::materialize`'s fallback).
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    if !crate::content_root::has_content(src, crate::content_root::Expect::Dir)? {
        return Ok(());
    }
    for relpath in crate::instances::import::pipeline::collect_files(src)? {
        let from = src.join(&relpath);
        let to = dst.join(&relpath);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::io(parent.display().to_string(), e))?;
        }
        std::fs::copy(&from, &to).map_err(|e| Error::io(to.display().to_string(), e))?;
    }
    Ok(())
}

/// Full clone orchestration: reserve a unique slug dir for `new_name`, copy
/// the content per `options`, write `instance.json` last, and return the new
/// instance with computed `ready`/`has_icon`. Any failure removes the
/// half-built directory (the reserved slug never leaks).
///
/// The clone does NOT become the active instance — the user is branching,
/// not switching.
pub fn clone_instance(
    app: &tauri::AppHandle,
    source_id: &str,
    new_name: String,
    options: &CloneOptions,
    mut progress: impl FnMut(CloneStep, u32, u32),
) -> Result<InstanceWithStatus> {
    let src = crate::instances::read_instance(app, source_id)?;
    let src_root =
        crate::paths::instance_dir(app, source_id).map_err(|e| Error::io("<instance_dir>", e))?;
    let instances_parent =
        crate::paths::instances_dir(app).map_err(|e| Error::io("<instances_dir>", e))?;

    let (id, dst_root) =
        crate::naming::reserve_unique_dir(&instances_parent, &new_name, None, "instance")?;
    let cleanup = crate::naming::DirCleanup::new(&dst_root);

    std::fs::create_dir_all(dst_root.join(".minecraft"))
        .map_err(|e| Error::io(dst_root.display().to_string(), e))?;
    copy_clone_content(&src_root, &dst_root, options, &mut progress)?;

    let file = cloned_instance_file(
        &src,
        id.clone(),
        new_name,
        crate::instances::unix_ms_f64(),
        options.settings,
        crate::instances::memory::default_heap_mb(crate::platform::total_system_ram_mb()),
    );
    let json_path =
        crate::paths::instance_json(app, &id).map_err(|e| Error::io("<instance_json>", e))?;
    crate::instances::store::write_instance_json(&json_path, &file)?;

    let versions_dir =
        crate::paths::versions_dir(app).map_err(|e| Error::io("<versions_dir>", e))?;
    let ready = crate::instances::status::ready_status(&versions_dir, &file);
    let has_icon = crate::instances::icon::has_icon(&dst_root.join("icon.png"));
    cleanup.keep();
    let from_friend = crate::mods::modpack::friend::view::is_from_friend(&dst_root, &file);
    Ok(InstanceWithStatus::from_file(
        &file,
        ready,
        has_icon,
        from_friend,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instances::schema::{ImportProvenance, LoaderKind};

    fn all_off() -> CloneOptions {
        CloneOptions {
            saves: false,
            settings: false,
            packs: false,
            config: false,
            options_txt: false,
            playtime: false,
            mod_data: false,
        }
    }

    fn source_file() -> InstanceFile {
        InstanceFile {
            id: "Source".into(),
            uid: None,
            name: "Source".into(),
            mc_version: "1.20.1".into(),
            loader: LoaderKind::Fabric,
            loader_version: Some("0.16.5".into()),
            max_heap_mb: 8192,
            min_heap_mb: Some(4096),
            extra_jvm_args: "-XX:+UseG1GC".into(),
            created_unix_ms: 1_700_000_000_000.0,
            mrpack_name: Some("Fabulously Optimized".into()),
            mrpack_version: Some("5.9.0".into()),
            mrpack_project_id: Some("1KVo5zza".into()),
            mrpack_source: Some(crate::mods::platform::ModSource::Modrinth),
            mrpack_summary: Some("A pack".into()),
            mrpack_version_id: Some("vyRB9jtS".into()),
            integrity: Some(crate::verify::IntegrityStatus {
                healthy: false,
                checked_unix_ms: 1_700_000_000_000.0,
                categories: vec![],
                problem_count: 2,
                forge_installer: None,
                manifest_recoverable: false,
            }),
            imported_from: Some(ImportProvenance {
                launcher: crate::instances::schema::ForeignLauncher::Prism,
                source_name: "FO".into(),
                source_path: r"C:\prism\instances\FO".into(),
                imported_unix_ms: 1_700_000_000_000.0,
            }),
            created_from_server: Some("srv-1".into()),
            handled_log_sig: Some("sig".into()),
            java: Some(crate::java::JavaChoice::Custom {
                path: "/opt/jdk-21/bin/java".into(),
            }),
            file_access: Some(crate::isolation::FileAccess::default()),
        }
    }

    // ---- cloned_instance_file -------------------------------------------

    #[test]
    fn cloned_file_copies_settings_when_selected() {
        let c = cloned_instance_file(
            &source_file(),
            "Copy".into(),
            "Copy".into(),
            1.0,
            true,
            3000,
        );
        assert_eq!(c.max_heap_mb, 8192);
        assert_eq!(c.min_heap_mb, Some(4096));
        assert_eq!(c.extra_jvm_args, "-XX:+UseG1GC");
        assert_eq!(c.java, source_file().java);
    }

    #[test]
    fn cloned_file_uses_defaults_when_settings_not_selected() {
        let c = cloned_instance_file(
            &source_file(),
            "Copy".into(),
            "Copy".into(),
            1.0,
            false,
            3000,
        );
        assert_eq!(c.max_heap_mb, 3000, "adaptive default, like a fresh create");
        assert_eq!(c.min_heap_mb, None);
        assert_eq!(c.extra_jvm_args, "");
        assert_eq!(
            c.java, None,
            "the clone runs on Lucerna's Java, like a fresh create"
        );
    }

    #[test]
    fn cloned_file_always_carries_version_loader_and_mrpack() {
        let src = source_file();
        let c = cloned_instance_file(&src, "Copy".into(), "Copy 2".into(), 42.0, false, 3000);
        assert_eq!(c.mc_version, src.mc_version);
        assert_eq!(c.loader, src.loader);
        assert_eq!(c.loader_version, src.loader_version);
        assert_eq!(c.mrpack_name, src.mrpack_name);
        assert_eq!(c.mrpack_version, src.mrpack_version);
        assert_eq!(c.mrpack_project_id, src.mrpack_project_id);
        assert_eq!(c.mrpack_source, src.mrpack_source);
        assert_eq!(c.mrpack_summary, src.mrpack_summary);
        assert_eq!(c.mrpack_version_id, src.mrpack_version_id);
        assert_eq!(c.imported_from, src.imported_from);
        // Fresh identity fields.
        assert_eq!(c.id, "Copy");
        assert_eq!(c.name, "Copy 2");
        assert_eq!(c.created_unix_ms, 42.0);
    }

    #[test]
    fn cloned_file_clears_integrity_handled_sig_and_server_link() {
        let c = cloned_instance_file(
            &source_file(),
            "Copy".into(),
            "Copy".into(),
            1.0,
            true,
            3000,
        );
        assert_eq!(c.integrity, None, "clone has not been verified");
        assert_eq!(c.file_access, None, "its folders were not opened to it");
        assert_eq!(c.handled_log_sig, None, "no logs are copied");
        assert_eq!(
            c.created_from_server, None,
            "origin server keeps one canonical client instance"
        );
    }

    // ---- copy_clone_content ---------------------------------------------

    fn write(p: &Path, body: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    /// Source instance dir with one file in every copyable location.
    fn full_source(root: &Path) {
        write(&root.join(".minecraft/mods/sodium.jar"), "MOD");
        write(&root.join("lucerna/installed-mods.json"), "{\"mods\":[]}");
        write(&root.join(".minecraft/saves/world/level.dat"), "SAVE");
        write(&root.join(".minecraft/config/sodium.toml"), "CFG");
        write(&root.join(".minecraft/resourcepacks/pack.zip"), "RP");
        write(&root.join(".minecraft/shaderpacks/shader.zip"), "SH");
        write(&root.join(".minecraft/options.txt"), "version:3465");
        write(&root.join("icon.png"), "PNG");
        // Two files (one nested) so a recursive-copy regression that only
        // handles a single flat file, or only the top level, is caught.
        write(&root.join("datapacks/vm.zip"), "PACK");
        write(&root.join("datapacks/nested/extra.zip"), "PACK2");
        write(
            &root.join("lucerna/installed-datapacks.json"),
            "{\"packs\":[]}",
        );
        write(
            &root.join(".lucerna/playtime.json"),
            "{\"total_seconds\":60}",
        );
        write(
            &root.join(".lucerna/journal.jsonl"),
            "{\"at_unix_ms\":1.0,\"event\":{\"kind\":\"content\",\"action\":\"mod_installed\",\"subject\":\"Sodium\",\"from_version\":null,\"to_version\":null,\"affected\":null}}\n",
        );
    }

    fn no_progress() -> impl FnMut(CloneStep, u32, u32) {
        |_, _, _| {}
    }

    #[test]
    fn a_loader_cache_in_mods_does_not_travel() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        write(&src.join(".minecraft/mods/a.jar"), "MOD");
        write(&src.join(".minecraft/mods/.connector/b.jar"), "CACHE");
        copy_clone_content(&src, &dst, &all_off(), &mut no_progress()).unwrap();
        assert!(dst.join(".minecraft/mods/a.jar").is_file());
        assert!(!dst.join(".minecraft/mods/.connector").exists());
    }

    #[test]
    fn copy_content_always_copies_mods_and_registry() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);

        copy_clone_content(&src, &dst, &all_off(), &mut no_progress()).unwrap();

        assert!(dst.join(".minecraft/mods/sodium.jar").is_file());
        assert!(dst.join("lucerna/installed-mods.json").is_file());
        assert!(!dst.join(".minecraft/saves").exists(), "saves not selected");
        assert!(!dst.join(".minecraft/config").exists());
        assert!(!dst.join(".minecraft/options.txt").exists());
        assert!(!dst.join(".lucerna/playtime.json").exists());
    }

    #[test]
    fn copy_content_always_copies_the_mod_groups() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        std::fs::write(src.join("lucerna/mod-groups.json"), r#"{"groups":[]}"#).unwrap();

        copy_clone_content(&src, &dst, &all_off(), &mut no_progress()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join("lucerna/mod-groups.json")).unwrap(),
            r#"{"groups":[]}"#
        );
    }

    #[test]
    fn copy_content_copies_saves_only_when_selected() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        let options = CloneOptions {
            saves: true,
            ..all_off()
        };

        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join(".minecraft/saves/world/level.dat")).unwrap(),
            "SAVE"
        );
        assert!(!dst.join(".minecraft/config").exists());
    }

    #[test]
    fn copy_content_carries_the_datapack_library_and_registry_when_saves_selected() {
        // The datapack library lives at the instance root, outside
        // `.minecraft/`, so it cannot ride on `ContentCategory::Saves` — it is
        // gated on the same `saves` flag by a separate, dedicated copy
        // because a datapack library without its worlds is inert.
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        let options = CloneOptions {
            saves: true,
            ..all_off()
        };

        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();

        // Both library files, including the nested one — proves the copy is
        // actually recursive and not limited to a single flat file.
        assert_eq!(
            std::fs::read_to_string(dst.join("datapacks/vm.zip")).unwrap(),
            "PACK"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("datapacks/nested/extra.zip")).unwrap(),
            "PACK2"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("lucerna/installed-datapacks.json")).unwrap(),
            "{\"packs\":[]}"
        );
    }

    #[test]
    fn copy_content_skips_the_datapack_library_when_saves_not_selected() {
        // Otherwise the gating on `saves` is untested — a regression that
        // always copies the library regardless of the option would not be
        // caught by the "selected" test alone.
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);

        copy_clone_content(&src, &dst, &all_off(), &mut no_progress()).unwrap();

        assert!(!dst.join("datapacks").exists());
        assert!(!dst.join("lucerna/installed-datapacks.json").exists());
    }

    #[test]
    fn copy_content_packs_copies_resourcepacks_and_shaderpacks() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        let options = CloneOptions {
            packs: true,
            ..all_off()
        };

        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();

        assert!(dst.join(".minecraft/resourcepacks/pack.zip").is_file());
        assert!(dst.join(".minecraft/shaderpacks/shader.zip").is_file());
        assert!(!dst.join(".minecraft/saves").exists());
    }

    #[test]
    fn copy_content_copies_options_txt_icon_and_playtime() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        let options = CloneOptions {
            options_txt: true,
            playtime: true,
            ..all_off()
        };

        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join(".minecraft/options.txt")).unwrap(),
            "version:3465"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("icon.png")).unwrap(),
            "PNG"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join(".lucerna/playtime.json")).unwrap(),
            "{\"total_seconds\":60}"
        );
    }

    #[test]
    fn clone_never_inherits_the_source_journal() {
        // The journal is the history of what was done to THIS instance, so a
        // clone starts empty — nothing has been done to it yet. `.lucerna/` is
        // copied file-by-file (playtime only); this pins that a future blanket
        // copy of the whole meta dir cannot silently hand over the history.
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        let everything = CloneOptions {
            saves: true,
            settings: true,
            packs: true,
            config: true,
            options_txt: true,
            playtime: true,
            mod_data: true,
        };

        copy_clone_content(&src, &dst, &everything, &mut no_progress()).unwrap();

        assert!(
            dst.join(".lucerna/playtime.json").is_file(),
            "playtime still copies when selected"
        );
        assert!(
            !dst.join(".lucerna/journal.jsonl").exists(),
            "the clone must not inherit the source instance's journal"
        );
    }

    #[test]
    fn copy_content_skips_playtime_when_not_selected() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);

        copy_clone_content(&src, &dst, &all_off(), &mut no_progress()).unwrap();

        assert!(!dst.join(".lucerna").exists());
        assert!(dst.join("icon.png").is_file(), "icon copies regardless");
    }

    #[test]
    fn copy_content_tolerates_missing_source_dirs() {
        // A bare instance: `.minecraft` exists but is empty — no mods dir, no
        // registry, no icon, no playtime. Everything selected must still be Ok.
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        std::fs::create_dir_all(src.join(".minecraft")).unwrap();
        let options = CloneOptions {
            saves: true,
            settings: true,
            packs: true,
            config: true,
            options_txt: true,
            playtime: true,
            mod_data: true,
        };

        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();

        assert!(!dst.join(".minecraft/mods").exists());
        assert!(!dst.join("icon.png").exists());
    }

    #[test]
    fn copy_content_leaves_source_intact() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        let options = CloneOptions {
            saves: true,
            settings: true,
            packs: true,
            config: true,
            options_txt: true,
            playtime: true,
            mod_data: true,
        };

        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();

        assert_eq!(
            std::fs::read_to_string(src.join(".minecraft/mods/sodium.jar")).unwrap(),
            "MOD"
        );
        assert_eq!(
            std::fs::read_to_string(src.join(".minecraft/saves/world/level.dat")).unwrap(),
            "SAVE"
        );
        assert_eq!(
            std::fs::read_to_string(src.join("icon.png")).unwrap(),
            "PNG"
        );
    }

    #[test]
    fn copy_content_reports_progress_per_category() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        full_source(&src);
        let options = CloneOptions {
            saves: true,
            ..all_off()
        };

        let mut seen: Vec<(CloneStep, u32, u32)> = Vec::new();
        copy_clone_content(&src, &dst, &options, &mut |cat, cur, tot| {
            seen.push((cat, cur, tot));
        })
        .unwrap();

        assert!(seen.contains(&(CloneStep::Mods, 1, 1)));
        assert!(seen.contains(&(CloneStep::Saves, 1, 1)));
    }

    #[test]
    fn mod_data_copies_whole_map_trees_including_single_player() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        for rel in [
            "xaero/minimap/New World/sp.txt",
            "xaero/minimap/Multiplayer_a/mp.txt",
            "schematics/a.nbt",
        ] {
            let p = src.join(".minecraft").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        std::fs::create_dir_all(dst.join(".minecraft")).unwrap();
        let options = CloneOptions {
            mod_data: true,
            ..all_off()
        };
        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();
        for rel in [
            "xaero/minimap/New World/sp.txt",
            "xaero/minimap/Multiplayer_a/mp.txt",
            "schematics/a.nbt",
        ] {
            assert!(dst.join(".minecraft").join(rel).is_file(), "{rel}");
        }
    }

    #[test]
    fn packs_bring_their_registry() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        std::fs::create_dir_all(src.join(".minecraft/resourcepacks")).unwrap();
        std::fs::write(src.join(".minecraft/resourcepacks/p.zip"), b"p").unwrap();
        std::fs::write(src.join("installed-assets.json"), br#"{"assets":[]}"#).unwrap();
        std::fs::create_dir_all(dst.join(".minecraft")).unwrap();
        let options = CloneOptions {
            packs: true,
            ..all_off()
        };
        copy_clone_content(&src, &dst, &options, &mut no_progress()).unwrap();
        assert_eq!(
            std::fs::read(dst.join("installed-assets.json")).unwrap(),
            br#"{"assets":[]}"#
        );
    }

    #[test]
    fn copy_meta_file_refuses_an_unreadable_root() {
        let tmp = tempfile::tempdir().unwrap();
        let src = crate::content_root::test_links::unstattable(tmp.path()).join("icon.png");
        let res = copy_meta_file(&src, &tmp.path().join("dst/icon.png"));
        assert!(
            res.is_err(),
            "could-not-tell must not read as no-icon: {res:?}"
        );
    }
}
