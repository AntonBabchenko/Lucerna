//! Bring an instance made from a friend's file to a newer one, all or nothing
//! (spec §5.3). A sibling of `modpack::apply`, not a mode of it: a pack update
//! re-adds every old bundled entry, writes a record without `share` and always
//! names a catalogue version.
//!
//! Path-based (no `AppHandle`), like its sibling: the command keeps the
//! maintenance claim, the downloads, the world backups and the report.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha1::{Digest, Sha1};
use tokio::fs;

use crate::error::Error;
use crate::mods::install::{self, ProgressFn};
use crate::mods::installed::{self, PackOrigin, PackOriginFile, ShareReceived};
use crate::mods::modpack::friend::diff::{self, Incoming, ModPlan, OnDisk};
use crate::mods::modpack::friend::format::Includes;
use crate::mods::modpack::friend::settings::{self, SettingStep, Shipped};
use crate::mods::modpack::schema::{EnvSupport, InertLoaderJar, ModpackFile, ModpackSummary};
use crate::mods::modpack::{import, overrides};
use crate::mods::platform::{InstalledMod, ModSource};
use crate::mods::txn::{self, KeptAside, Plan, PriorInstance, SetAsideDisposal, StageEntry};
use crate::mods::{local, preflight, same_mod};
use crate::tasks::{DetailOutcome, TaskDetail};

pub type RecycleFn = dyn Fn(PathBuf) -> std::io::Result<()> + Send + Sync;

/// What an instance and a newer file are compared by.
pub struct Compare<'a> {
    pub data_dir: &'a Path,
    pub inst_root: &'a Path,
    /// `paths::jar_scan_cache_file`; `None` only makes the reading slower.
    pub scan_cache: Option<&'a Path>,
    pub summary: &'a ModpackSummary,
    pub includes: Includes,
    pub archive: &'a [u8],
    pub old_origin: &'a PackOrigin,
}

pub struct FriendApply<'a> {
    pub compare: Compare<'a>,
    /// The user ticked "Take the friend's settings".
    pub take_sender_settings: bool,
    pub recycle: Arc<RecycleFn>,
}

pub struct FriendApplied {
    pub details: Vec<TaskDetail>,
    pub inert_loader_jars: Vec<InertLoaderJar>,
    /// Where the user's own replaced files are, when the Recycle Bin did not
    /// take them.
    pub left_in: Option<String>,
}

/// Where a file of the new set comes from.
#[derive(Debug, Clone)]
enum Source {
    /// Index into `summary.files`.
    Link(usize),
    /// Index of the archive entry, and the size of what it holds.
    Inside { entry: usize, size: u64 },
}

/// A settings file the new set brings, next to what is on disk.
pub(crate) struct Setting {
    shipped: Shipped,
    pub(crate) step: SettingStep,
    /// SHA-1 of the file there now.
    disk_sha1: Option<String>,
}

/// The one comparison behind both the window and the update, so that what the
/// user confirmed is what happens.
pub(crate) struct Comparison {
    rows: Vec<InstalledMod>,
    pub(crate) incoming: Vec<Incoming>,
    sources: Vec<Source>,
    pub(crate) disk: Vec<OnDisk>,
    pub(crate) plan: ModPlan,
    pub(crate) settings: Vec<Setting>,
}

pub(crate) async fn compare(a: &Compare<'_>, progress: &ProgressFn) -> Result<Comparison, Error> {
    compare_within(a, progress, overrides::AGGREGATE_CAP).await
}

/// `cap`: how much may lie in the file, unpacked.
async fn compare_within(
    a: &Compare<'_>,
    progress: &ProgressFn,
    cap: u64,
) -> Result<Comparison, Error> {
    let rows = installed::list(a.inst_root).await?;
    let (incoming, sources, inside_ids) = incoming(a, cap).await?;
    let left = sources.iter().fold(cap, |left, s| match s {
        Source::Inside { size, .. } => left.saturating_sub(*size),
        Source::Link(_) => left,
    });
    let disk = on_disk(a, &rows, &incoming).await?;

    // The ids the loader reads in each jar: what makes two files one mod when no
    // site knows them both.
    let parsed = preflight::parse_instance(
        a.inst_root,
        a.scan_cache,
        a.summary.loader,
        &a.summary.game_version,
        None,
    )
    .await?;
    let ids_by_sha: HashMap<String, BTreeSet<String>> = parsed
        .rows
        .iter()
        .map(|r| {
            (
                r.parsed.sha1.to_ascii_lowercase(),
                same_mod::loader_ids(&r.parsed.manifest, parsed.loader, parsed.era),
            )
        })
        .collect();
    let disk_ids = |k: usize| ids_by_sha.get(&disk[k].sha1.to_ascii_lowercase());

    let aliases = crate::mods::cross_ids::load_alias_map(a.inst_root, &rows).await;
    // `disk` starts with the rows, in their order.
    let same_project = |i: usize, k: usize| {
        let (Some((source, project)), Some(row)) = (&incoming[i].identity, rows.get(k)) else {
            return false;
        };
        let (Some(row_source), Some(row_project)) = (row.source, row.project_id.as_ref()) else {
            return false;
        };
        (row_source == *source && row_project == project)
            || aliases
                .own_of(*source, project)
                .is_some_and(|(s, p)| *s == row_source && p == row_project)
    };

    // A linked jar is read only when it could be a mod that is here under another
    // project: when something on both sides is left without a pair. It is a file
    // the update downloads anyway.
    let mut incoming_ids = inside_ids;
    let known = |i: usize, k: usize| {
        incoming[i].sha1.eq_ignore_ascii_case(&disk[k].sha1) || same_project(i, k)
    };
    let lone_disk = (0..rows.len()).any(|k| {
        disk_ids(k).is_some_and(|ids| !ids.is_empty()) && !(0..incoming.len()).any(|i| known(i, k))
    });
    if lone_disk {
        for (i, source) in sources.iter().enumerate() {
            let Source::Link(at) = source else { continue };
            if !is_mod(&incoming[i].rel) || (0..rows.len()).any(|k| known(i, k)) {
                continue;
            }
            let f = &a.summary.files[*at];
            let sha = f.sha1.to_ascii_lowercase();
            let fetched =
                install::fetch_to_cache(a.data_dir, &f.url, &sha, f.size, "modpacks", progress)
                    .await?;
            let bytes = fs::read(&fetched.path)
                .await
                .map_err(|e| Error::io(&f.filename, e))?;
            incoming_ids[i] = jar_ids(a.summary, bytes).await;
        }
    }

    let plan = diff::plan(
        &incoming,
        &disk,
        &a.old_origin.files,
        share_of(a.old_origin).map_or(&[], |s| s.friend_owned.as_slice()),
        a.includes,
        &|i, k| {
            same_project(i, k)
                || disk_ids(k).is_some_and(|ids| same_mod::same_mod(&incoming_ids[i], ids))
        },
    )?;
    let settings = compare_settings(a, left).await?;
    Ok(Comparison {
        rows,
        incoming,
        sources,
        disk,
        plan,
        settings,
    })
}

impl Comparison {
    /// What the window calls an incoming file: by its file name. The name in a
    /// CurseForge item is what the sender wrote, and may say anything.
    pub(crate) fn incoming_name(&self, at: usize) -> String {
        file_name(&self.incoming[at].rel).to_string()
    }

    pub(crate) fn lies_inside(&self, at: usize) -> bool {
        matches!(self.sources[at], Source::Inside { .. })
    }

    /// The name of a file on disk: the mod's, or the file's for a pack.
    pub(crate) fn disk_name(&self, at: usize) -> String {
        match self.rows.get(at) {
            Some(row) => row.name.clone(),
            None => file_name(&self.disk[at].rel).to_string(),
        }
    }

    /// The linked files this update places, to be downloaded before it starts.
    pub(crate) fn downloads<'a>(&self, summary: &'a ModpackSummary) -> Vec<&'a ModpackFile> {
        self.plan
            .place
            .iter()
            .filter_map(|p| match self.sources[p.incoming] {
                Source::Link(at) => Some(&summary.files[at]),
                Source::Inside { .. } => None,
            })
            .collect()
    }
}

type IncomingFiles = (Vec<Incoming>, Vec<Source>, Vec<BTreeSet<String>>);

/// The files of the new set, and the loader ids of the jars that lie in the file.
async fn incoming(a: &Compare<'_>, cap: u64) -> Result<IncomingFiles, Error> {
    let mut out: IncomingFiles = Default::default();
    let mut total = 0_u64;
    for (at, f) in a.summary.files.iter().enumerate() {
        out.0.push(Incoming {
            rel: f.install_path.clone(),
            sha1: f.sha1.to_ascii_lowercase(),
            identity: (!f.project_id.is_empty()).then(|| (f.source, f.project_id.clone())),
        });
        out.1.push(Source::Link(at));
        out.2.push(BTreeSet::new());
    }
    let mut zip = overrides::open_archive(a.archive)?;
    for (entry, rel) in overrides::work_list(&mut zip)? {
        if !overrides::is_tracked_bundled_path(&rel) {
            continue;
        }
        let bytes = entry_bytes(&mut zip, entry, &rel)?;
        total = total.saturating_add(bytes.len() as u64);
        if total > cap {
            return Err(settings::too_much(&rel));
        }
        out.0.push(Incoming {
            sha1: hex::encode(Sha1::digest(&bytes)),
            identity: None,
            rel: rel.clone(),
        });
        out.1.push(Source::Inside {
            entry,
            size: bytes.len() as u64,
        });
        out.2.push(if is_mod(&rel) {
            jar_ids(a.summary, bytes).await
        } else {
            BTreeSet::new()
        });
    }
    Ok(out)
}

/// An entry the new set needs: one that is too big fails the update. An import
/// may leave such a file out and say so; here the set would quietly differ.
fn entry_bytes(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    entry: usize,
    rel: &str,
) -> Result<Vec<u8>, Error> {
    settings::read_entry(zip, entry)?.ok_or_else(|| Error::FriendFileInvalid {
        entry: rel.to_string(),
        details: "it is too big".into(),
    })
}

/// Empty when the jar cannot be read: then it is paired by its site or its bytes.
async fn jar_ids(summary: &ModpackSummary, bytes: Vec<u8>) -> BTreeSet<String> {
    let era = local::descriptor_era(&summary.game_version);
    match preflight::scan_loose_jar(bytes, era).await {
        Some(jar) => same_mod::loader_ids(&jar.manifest, summary.loader, era),
        None => BTreeSet::new(),
    }
}

/// The mods by their rows, then the zipped packs this update could touch: only
/// those with a name the old or the new set uses, so nothing else is hashed.
async fn on_disk(
    a: &Compare<'_>,
    rows: &[InstalledMod],
    incoming: &[Incoming],
) -> Result<Vec<OnDisk>, Error> {
    let mut out: Vec<OnDisk> = rows
        .iter()
        .map(|m| OnDisk {
            rel: format!("mods/{}", installed::on_disk_name(m)),
            sha1: m.sha1.to_ascii_lowercase(),
            enabled: m.enabled,
        })
        .collect();
    let names: BTreeSet<&str> = incoming
        .iter()
        .map(|i| i.rel.as_str())
        .chain(a.old_origin.files.iter().map(|f| f.install_path.as_str()))
        .filter(|rel| !is_mod(rel) && crate::mods::modpack::path_safety::is_safe_relative_path(rel))
        .collect();
    for name in names {
        for (rel, enabled) in [
            (name.to_string(), true),
            (format!("{name}.disabled"), false),
        ] {
            let path = txn::content_path(a.inst_root, &rel);
            if let Some(sha1) = txn::file_sha1(&path).await.map_err(|e| io_err(&path, e))? {
                out.push(OnDisk { rel, sha1, enabled });
            }
        }
    }
    Ok(out)
}

async fn compare_settings(a: &Compare<'_>, cap: u64) -> Result<Vec<Setting>, Error> {
    let synced = overrides::SyncedFiles::new(crate::settings_sync::synced_files(a.inst_root)?);
    let mut out = Vec::new();
    for shipped in settings::shipped_within(a.archive, cap)? {
        if synced.covers(&shipped.rel) {
            continue;
        }
        let path = txn::content_path(a.inst_root, &shipped.rel);
        let there = match fs::read(&path).await {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_err(&path, e)),
        };
        let base = share_of(a.old_origin).and_then(|s| s.baseline.get(&shipped.rel));
        let disk = there
            .as_ref()
            .map(|b| settings::content_hash(&shipped.rel, b));
        out.push(Setting {
            step: settings::step(base.map(String::as_str), disk.as_deref(), &shipped.hash),
            disk_sha1: there.map(|b| hex::encode(Sha1::digest(&b))),
            shipped,
        });
    }
    Ok(out)
}

/// Apply the newer file. A step that fails is undone and reported as
/// `ModpackUpdateRolledBack`; an error before `begin` changed nothing.
pub async fn apply(a: FriendApply<'_>, progress: &ProgressFn) -> Result<FriendApplied, Error> {
    let root = a.compare.inst_root;
    let lock = txn::lock(root).await;
    let found = compare(&a.compare, progress).await?;
    let prior = PriorInstance::of(&crate::instances::store::read_instance_json(
        &root.join("instance.json"),
    )?);
    let steps = Steps::of(&a, &found).await?;
    let own = steps.own.clone();
    let txn = txn::begin(lock, steps.plan(&a, &found, prior).await?).await?;
    let ran = match run(&txn, &a, &found, &steps, progress).await {
        Ok(ran) => ran,
        Err((file_name, cause)) => {
            return Err(txn
                .rollback_as(cause, |cause| Error::ModpackUpdateRolledBack {
                    file_name,
                    cause: Box::new(cause),
                })
                .await)
        }
    };
    let ((details, inert_loader_jars), kept) = txn.finish_kept(Ok(ran)).await?;
    let left_in = dispose(kept, own, Arc::clone(&a.recycle)).await;
    bring_pack_rows_in_line(root, &a, &found).await;
    Ok(FriendApplied {
        details,
        inert_loader_jars,
        left_in,
    })
}

/// What the comparison comes to on disk.
struct Steps {
    stage: Vec<StageEntry>,
    /// Of `stage`, the user's own files: they go to the Recycle Bin.
    own: HashSet<String>,
    /// Indexes into `Comparison::settings`.
    settings: Vec<usize>,
}

impl Steps {
    async fn of(a: &FriendApply<'_>, found: &Comparison) -> Result<Self, Error> {
        let mut out = Steps {
            stage: Vec::new(),
            own: HashSet::new(),
            settings: Vec::new(),
        };
        for s in &found.plan.set_aside {
            let d = &found.disk[s.disk];
            out.stage.push(StageEntry {
                rel: d.rel.clone(),
                sha1: d.sha1.clone(),
                // `disk` starts with the rows, in their order.
                row: found.rows.get(s.disk).cloned(),
            });
            if s.friends {
                out.own.insert(d.rel.clone());
            }
        }
        for (i, s) in found.settings.iter().enumerate() {
            let conflict = s.step == SettingStep::Conflict;
            if s.step != SettingStep::TakeNew && !(conflict && a.take_sender_settings) {
                continue;
            }
            out.settings.push(i);
            if let Some(sha1) = &s.disk_sha1 {
                out.stage.push(StageEntry {
                    rel: s.shipped.rel.clone(),
                    sha1: sha1.clone(),
                    row: None,
                });
                if conflict {
                    out.own.insert(s.shipped.rel.clone());
                }
            }
        }
        Ok(out)
    }

    async fn plan(
        &self,
        a: &FriendApply<'_>,
        found: &Comparison,
        prior: PriorInstance,
    ) -> Result<Plan, Error> {
        let c = &a.compare;
        let staged: HashSet<String> = self
            .stage
            .iter()
            .map(|s| s.rel.to_ascii_lowercase())
            .collect();
        let mut zip = overrides::open_archive(c.archive)?;
        let mut create = Vec::new();
        for p in &found.plan.place {
            let inc = &found.incoming[p.incoming];
            let project = inc.identity.as_ref().map(|(_, project)| project.clone());
            create.push(
                txn::plan_create(
                    c.inst_root,
                    &found.rows,
                    placed_rel(&inc.rel, p.disabled),
                    inc.sha1.clone(),
                    project,
                    &staged,
                )
                .await?,
            );
        }
        for i in &self.settings {
            let s = &found.settings[*i].shipped;
            let sha1 = hex::encode(Sha1::digest(entry_bytes(&mut zip, s.index, &s.rel)?));
            create.push(
                txn::plan_create(c.inst_root, &found.rows, s.rel.clone(), sha1, None, &staged)
                    .await?,
            );
        }
        Ok(Plan {
            kind: txn::TxnKind::PackUpdate {
                pack: c.old_origin.project_name.clone(),
                from: c.old_origin.version.clone(),
                to: c.summary.version.clone(),
            },
            create,
            prior_pack_origin: Some(c.old_origin.clone()),
            prior_instance: Some(prior),
            set_aside: if self.stage.is_empty() {
                SetAsideDisposal::Delete
            } else {
                SetAsideDisposal::Keep {
                    folder: format!(
                        "replaced-{}",
                        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
                    ),
                }
            },
            stage: self.stage.clone(),
        })
    }
}

/// A mod is placed switched on and then switched off, as the launcher does it; a
/// pack has no such step and takes its name at once.
fn placed_rel(rel: &str, disabled: bool) -> String {
    if disabled && !is_mod(rel) {
        format!("{rel}.disabled")
    } else {
        rel.to_string()
    }
}

type Ran = (Vec<TaskDetail>, Vec<InertLoaderJar>);

/// The steps inside the transaction. An error names the file it stopped at.
async fn run(
    txn: &txn::Txn,
    a: &FriendApply<'_>,
    found: &Comparison,
    steps: &Steps,
    progress: &ProgressFn,
) -> Result<Ran, (Option<String>, Error)> {
    let c = &a.compare;
    let root = c.inst_root;
    let at = |rel: &str| {
        let name = file_name(rel).to_string();
        move |cause: Error| (Some(name), cause)
    };
    for entry in &txn.plan().stage {
        txn.stage(entry).await.map_err(at(&entry.rel))?;
    }
    let mut details = Vec::new();
    for p in &found.plan.place {
        let inc = &found.incoming[p.incoming];
        let detail = match &found.sources[p.incoming] {
            Source::Link(i) => place_link(c, &c.summary.files[*i], p.disabled, progress).await,
            Source::Inside { entry, .. } => place_inside(c, *entry, inc, p.disabled).await,
        };
        details.push(detail.map_err(at(&inc.rel))?);
    }
    for i in &steps.settings {
        let s = &found.settings[*i].shipped;
        place_setting(c, s).await.map_err(at(&s.rel))?;
    }

    let whole = |cause: Error| (None, cause);
    let inert = import::classify_inert_loader_jars(
        &installed::mods_dir(root),
        c.summary.loader,
        &c.summary.game_version,
    );
    let origin = new_record(c, found, inert.clone());
    installed::set_pack_origin(root, origin)
        .await
        .map_err(whole)?;
    write_instance_fields(c).map_err(whole)?;
    Ok((details, inert))
}

async fn place_link(
    c: &Compare<'_>,
    f: &ModpackFile,
    disabled: bool,
    progress: &ProgressFn,
) -> Result<TaskDetail, Error> {
    if !is_mod(&f.install_path) {
        let placed = install::install_asset(
            c.data_dir,
            c.inst_root,
            &f.url,
            &f.sha1,
            f.size,
            &placed_rel(&f.install_path, disabled),
            progress,
        )
        .await?;
        let outcome = DetailOutcome::Installed {
            fetched: placed.fetched,
            placement: placed.placement,
        };
        return Ok(import::modpack_file_detail(f, Some(&f.sha1), outcome));
    }
    let mv = import::modpack_file_to_mod_version(f, &c.summary.game_version, c.summary.loader);
    let placed = install::install_one(c.data_dir, c.inst_root, mv, None, progress).await?;
    if disabled {
        install::disable(c.inst_root, &f.sha1.to_ascii_lowercase()).await?;
    }
    let outcome = match placed.placement {
        Some(placement) => DetailOutcome::Installed {
            fetched: placed.fetched,
            placement,
        },
        None => DetailOutcome::Unchanged,
    };
    Ok(import::modpack_file_detail(f, Some(&placed.sha1), outcome))
}

/// A file that lies in the archive. A jar gets its row in the same step: without
/// one it could not be switched off, and would look like a change from outside.
async fn place_inside(
    c: &Compare<'_>,
    entry: usize,
    inc: &Incoming,
    disabled: bool,
) -> Result<TaskDetail, Error> {
    let bytes = {
        let mut zip = overrides::open_archive(c.archive)?;
        entry_bytes(&mut zip, entry, &inc.rel)?
    };
    let filename = file_name(&inc.rel).to_string();
    if is_mod(&inc.rel) {
        local::install_local(c.inst_root, &filename, &bytes, None).await?;
        if disabled {
            install::disable(c.inst_root, &inc.sha1).await?;
        }
    } else {
        write_content(c.inst_root, &placed_rel(&inc.rel, disabled), &bytes).await?;
    }
    Ok(import::extracted_asset_detail(&overrides::ExtractedAsset {
        install_path: inc.rel.clone(),
        filename,
        sha1: inc.sha1.clone(),
        size: bytes.len() as u64,
    }))
}

async fn place_setting(c: &Compare<'_>, s: &Shipped) -> Result<(), Error> {
    let bytes = {
        let mut zip = overrides::open_archive(c.archive)?;
        entry_bytes(&mut zip, s.index, &s.rel)?
    };
    write_content(c.inst_root, &s.rel, &bytes).await
}

/// Write one file under `.minecraft/`, never through a folder link that leads
/// out of the instance.
async fn write_content(root: &Path, rel: &str, bytes: &[u8]) -> Result<(), Error> {
    let target = txn::content_path(root, rel);
    let mc = root.join(".minecraft");
    let parent = target.parent().unwrap_or(&mc);
    fs::create_dir_all(parent)
        .await
        .map_err(|e| io_err(parent, e))?;
    let resolve = |p: &Path| crate::pathsafe::ResolvedPath::resolve(p).map_err(|e| io_err(p, e));
    if !resolve(parent)?.is_within(&resolve(&mc)?) {
        // The path in the file was checked, so a folder on disk leads away.
        return Err(Error::FriendFolderLinked {
            folder: rel.split('/').next().unwrap_or(rel).to_string(),
        });
    }
    crate::mods::store::place_bytes(&target, bytes)
        .await
        .map_err(|e| io_err(&e.path, e.details()))
}

/// The pack record after the update: the new set, with what the next file will
/// be compared by.
fn new_record(c: &Compare<'_>, found: &Comparison, inert: Vec<InertLoaderJar>) -> PackOrigin {
    let all: Vec<&ModpackFile> = c.summary.files.iter().collect();
    let mut origin = import::build_pack_origin(c.summary, &all, None, &c.old_origin.project_name);
    for (inc, source) in found.incoming.iter().zip(&found.sources) {
        let Source::Inside { size, .. } = source else {
            continue;
        };
        let filename = file_name(&inc.rel);
        origin.files.push(PackOriginFile {
            sha1: inc.sha1.clone(),
            name: filename.trim_end_matches(".jar").to_string(),
            filename: filename.to_string(),
            install_path: inc.rel.clone(),
            url: String::new(),
            size: *size as f64,
            project_id: String::new(),
            version_id: String::new(),
            env_client: EnvSupport::Required,
            source: ModSource::Modrinth,
        });
    }
    let mut origin = import::with_carried_notes(origin, c.old_origin.clone(), inert);
    let shipped: BTreeMap<String, String> = found
        .settings
        .iter()
        .map(|s| (s.shipped.rel.clone(), s.shipped.hash.clone()))
        .collect();
    origin.share = c.summary.share.as_ref().map(|info| ShareReceived {
        share_id: info.share_id.clone(),
        revision: info.revision,
        created_unix_ms: info.created_unix_ms,
        baseline: match share_of(c.old_origin) {
            Some(old) => settings::next_baseline(&old.baseline, &shipped),
            None => shipped,
        },
        friend_owned: found.plan.friend_owned.clone(),
    });
    origin
}

/// The fields a transaction can put back, and only those: the instance's name
/// and the set's name stay what the user knows them by.
fn write_instance_fields(c: &Compare<'_>) -> Result<(), Error> {
    let path = c.inst_root.join("instance.json");
    let mut inst = crate::instances::store::read_instance_json(&path)?;
    crate::instances::apply_pack_update_fields(
        &mut inst,
        c.summary.version.clone(),
        c.summary.game_version.clone(),
        c.summary.loader,
        c.summary.loader_version.clone(),
        String::new(),
    );
    // No catalogue has this version, so there is no id to ask one about.
    inst.mrpack_version_id = None;
    crate::instances::store::write_instance_json(&path, &inst)
}

/// The set's own replaced files are deleted; the user's go to the Recycle Bin.
/// Returns where they are when they did not get there.
async fn dispose(kept: KeptAside, own: HashSet<String>, recycle: Arc<RecycleFn>) -> Option<String> {
    let folder = match kept {
        KeptAside::None => return None,
        // The next start moves them out and says where.
        KeptAside::InToken(at) => return (!own.is_empty()).then(|| at.display().to_string()),
        KeptAside::Moved(folder) => folder,
    };
    let at = folder.clone();
    let nothing_of_users = own.is_empty();
    let done = crate::platform::recycle_bin::off_thread(folder.clone(), move |folder| {
        if nothing_of_users {
            return std::fs::remove_dir_all(folder);
        }
        drop_others(&folder, &folder, &own)?;
        recycle(folder)
    })
    .await;
    match done {
        Ok(()) => None,
        Err(e) => {
            crate::diag!("[friend] replaced files stay in {} ({e})", at.display());
            // The set's own old files are only wasted space: the log is enough.
            (!nothing_of_users).then(|| at.display().to_string())
        }
    }
}

/// Delete the files under `dir` that are not in `own`, and folders left empty.
fn drop_others(dir: &Path, root: &Path, own: &HashSet<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            drop_others(&path, root, own)?;
            if std::fs::read_dir(&path)?.next().is_none() {
                std::fs::remove_dir(&path)?;
            }
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(std::io::Error::other)?
            .to_string_lossy()
            .replace('\\', "/");
        if !own.contains(&rel) {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// The list of resource packs and shaders is not part of the transaction. Rows
/// that cannot be written are logged; the next update writes them again.
async fn bring_pack_rows_in_line(root: &Path, a: &FriendApply<'_>, found: &Comparison) {
    for s in &found.plan.set_aside {
        let rel = &found.disk[s.disk].rel;
        let Some(kind) = install::content_kind_for_install_path(rel) else {
            continue;
        };
        if let Err(e) = crate::mods::assets::remove(root, kind, file_name(rel)).await {
            crate::diag!("[friend] the row of {rel} could not be removed: {e}");
        }
    }
    for (inc, source) in found.incoming.iter().zip(&found.sources) {
        let (name, site, project, version) = match source {
            Source::Link(i) => {
                let f = &a.compare.summary.files[*i];
                let known = !f.project_id.is_empty();
                (
                    f.name.as_str(),
                    known.then_some(f.source),
                    known.then(|| f.project_id.clone()),
                    known.then(|| f.version_id.clone()),
                )
            }
            Source::Inside { .. } => (file_name(&inc.rel), None, None, None),
        };
        import::register_asset_if_applicable(
            root,
            &inc.rel,
            file_name(&inc.rel),
            &inc.sha1,
            name,
            site,
            project,
            version,
        )
        .await;
    }
}

fn share_of(origin: &PackOrigin) -> Option<&ShareReceived> {
    origin.share.as_ref()
}

fn is_mod(rel: &str) -> bool {
    rel.starts_with("mods/")
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn io_err(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::ModsInstancePath {
        path: path.display().to_string(),
        details: e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::sync::Mutex;

    use sha1::{Digest, Sha1};
    use tempfile::TempDir;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::instances::schema::{InstanceFile, LoaderKind};
    use crate::mods::installed::{self, PackOriginFile, ShareReceived};
    use crate::mods::modpack::friend::settings::content_hash;
    use crate::mods::modpack::friend::view;
    use crate::mods::modpack::schema::{EnvSupport, FriendFileInfo, ModpackFile, ModpackFormat};
    use crate::mods::platform::ModSource;
    use crate::mods::{install, txn};

    const BOTH: Includes = Includes {
        resourcepacks: true,
        shaderpacks: true,
    };

    fn sha(body: &[u8]) -> String {
        hex::encode(Sha1::digest(body))
    }

    struct Fx {
        server: MockServer,
        data: TempDir,
        inst: TempDir,
        binned: Arc<Mutex<Vec<(String, Vec<u8>)>>>,
        _seam: crate::test_seam::SeamScope,
    }

    impl Fx {
        /// An instance made from revision 1: `old.jar` by link, the config
        /// `config/a.toml` = "one", plus things of the friend's own.
        async fn new() -> (Self, PackOrigin) {
            let fx = Fx {
                server: crate::mods::modpack::friend::test_site().await,
                data: TempDir::new().unwrap(),
                inst: TempDir::new().unwrap(),
                binned: Arc::default(),
                _seam: crate::test_seam::scope(&[(
                    "LUCERNA_EXTRA_ALLOWED_HOSTS",
                    "127.0.0.1, localhost",
                )]),
            };
            let inst: InstanceFile = serde_json::from_value(serde_json::json!({
                "id": "i", "name": "From Ann", "mc_version": "1.20.1", "loader": "fabric",
                "loader_version": "0.16.5", "max_heap_mb": 4096, "extra_jvm_args": "",
                "created_unix_ms": 0.0, "mrpack_name": "Ann's", "mrpack_version": "2027.1.1"
            }))
            .unwrap();
            crate::instances::store::write_instance_json(&fx.root().join("instance.json"), &inst)
                .unwrap();
            let old = fx.linked("old.jar", "p-old", b"old").await;
            fx.install(&old).await;
            for (rel, body) in [
                ("config/a.toml", "one"),
                ("options.txt", "mine"),
                ("saves/World/level.dat", "world"),
                ("mods/own.jar", "own"),
            ] {
                fx.write(rel, body.as_bytes());
            }
            // Take the friend's own jar into the registry, as the game page does.
            installed::list(fx.root()).await.unwrap();
            let origin = PackOrigin {
                project_id: None,
                source: ModSource::Modrinth,
                project_name: "Ann's".into(),
                version: "2027.1.1".into(),
                files: vec![recorded(&old)],
                missing_mods: vec![],
                skipped_overrides: vec![],
                resolved_missing: vec![],
                manual_supplied: vec![],
                inert_loader_jars: vec![],
                share: Some(ShareReceived {
                    share_id: "id".into(),
                    revision: 1,
                    created_unix_ms: 1.0,
                    baseline: BTreeMap::from([(
                        "config/a.toml".to_string(),
                        content_hash("config/a.toml", b"one"),
                    )]),
                    friend_owned: vec![],
                }),
            };
            installed::set_pack_origin(fx.root(), origin.clone())
                .await
                .unwrap();
            (fx, origin)
        }

        fn root(&self) -> &Path {
            self.inst.path()
        }
        fn write(&self, rel: &str, body: &[u8]) {
            let p = txn::content_path(self.root(), rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        fn read(&self, rel: &str) -> Option<String> {
            match std::fs::read(txn::content_path(self.root(), rel)) {
                Ok(b) => Some(String::from_utf8(b).unwrap()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => panic!("{rel}: {e}"),
            }
        }
        async fn linked(&self, name: &str, project: &str, body: &[u8]) -> ModpackFile {
            Mock::given(method("GET"))
                .and(path(format!("/{name}")))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
                .mount(&self.server)
                .await;
            self.unserved(name, project, body)
        }
        fn unserved(&self, name: &str, project: &str, body: &[u8]) -> ModpackFile {
            ModpackFile {
                project_id: project.into(),
                version_id: format!("v-{name}"),
                name: name.into(),
                filename: name.into(),
                install_path: format!("mods/{name}"),
                sha1: sha(body),
                md5: None,
                url: format!("{}/{name}", self.server.uri()),
                size: body.len() as f64,
                env_client: EnvSupport::Required,
                source: ModSource::Modrinth,
            }
        }
        async fn install(&self, f: &ModpackFile) {
            let mv = crate::mods::modpack::import::modpack_file_to_mod_version(
                f,
                "1.20.1",
                LoaderKind::Fabric,
            );
            install::install_one(self.data.path(), self.root(), mv, None, &nop())
                .await
                .unwrap();
        }
        /// Every file of the instance with its bytes.
        fn tree(&self) -> BTreeMap<String, Vec<u8>> {
            fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
                for e in std::fs::read_dir(dir).unwrap() {
                    let p = e.unwrap().path();
                    if p.is_dir() {
                        walk(&p, root, out);
                    } else {
                        let rel = p.strip_prefix(root).unwrap().display().to_string();
                        out.insert(rel, std::fs::read(&p).unwrap());
                    }
                }
            }
            let mut out = BTreeMap::new();
            walk(self.root(), self.root(), &mut out);
            out
        }
        fn summary(&self, revision: u32, links: Vec<ModpackFile>) -> ModpackSummary {
            ModpackSummary {
                format: ModpackFormat::Modrinth,
                name: "Renamed by Ann".into(),
                version: "2027.1.2".into(),
                game_version: "1.20.1".into(),
                loader: LoaderKind::Fabric,
                loader_version: Some("0.16.9".into()),
                files: links,
                unresolvable: vec![],
                has_overrides: true,
                has_client_overrides: false,
                has_saves_in_overrides: false,
                share: Some(FriendFileInfo {
                    share_id: "id".into(),
                    revision,
                    created_unix_ms: 2.0,
                    inside: vec![],
                }),
            }
        }
        /// What the window would say about such a file.
        async fn describe(
            &self,
            origin: &PackOrigin,
            revision: u32,
            links: Vec<ModpackFile>,
            inside: &[(&str, &[u8])],
        ) -> view::FriendDiff {
            let summary = self.summary(revision, links);
            let found = compare(
                &Compare {
                    data_dir: self.data.path(),
                    inst_root: self.root(),
                    scan_cache: None,
                    summary: &summary,
                    includes: BOTH,
                    archive: &archive(inside),
                    old_origin: origin,
                },
                &nop(),
            )
            .await
            .unwrap();
            let inst =
                crate::instances::store::read_instance_json(&self.root().join("instance.json"))
                    .unwrap();
            view::describe(&found, &summary, origin, &inst, "sum".into())
        }
        async fn apply(
            &self,
            origin: &PackOrigin,
            links: Vec<ModpackFile>,
            inside: &[(&str, &[u8])],
            take: bool,
        ) -> Result<FriendApplied, Error> {
            let binned = Arc::clone(&self.binned);
            let summary = self.summary(2, links);
            apply(
                FriendApply {
                    compare: Compare {
                        data_dir: self.data.path(),
                        inst_root: self.root(),
                        scan_cache: None,
                        summary: &summary,
                        includes: BOTH,
                        archive: &archive(inside),
                        old_origin: origin,
                    },
                    take_sender_settings: take,
                    recycle: Arc::new(move |folder| {
                        let mut out = BTreeMap::new();
                        collect(&folder, &folder, &mut out);
                        binned.lock().unwrap().extend(out);
                        std::fs::remove_dir_all(folder)
                    }),
                },
                &nop(),
            )
            .await
        }
        fn binned(&self) -> Vec<(String, String)> {
            self.binned
                .lock()
                .unwrap()
                .iter()
                .map(|(rel, b)| (rel.clone(), String::from_utf8(b.clone()).unwrap()))
                .collect()
        }
    }

    fn collect(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                collect(&p, root, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy();
                out.insert(rel.replace('\\', "/"), std::fs::read(&p).unwrap());
            }
        }
    }

    fn nop() -> ProgressFn {
        Box::new(|_, _, _| {})
    }

    fn recorded(f: &ModpackFile) -> PackOriginFile {
        PackOriginFile {
            sha1: f.sha1.clone(),
            name: f.name.clone(),
            filename: f.filename.clone(),
            install_path: f.install_path.clone(),
            url: f.url.clone(),
            size: f.size,
            project_id: f.project_id.clone(),
            version_id: f.version_id.clone(),
            env_client: EnvSupport::Required,
            source: f.source,
        }
    }

    fn archive(inside: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default;
        w.start_file("modrinth.index.json", opts()).unwrap();
        w.write_all(b"{}").unwrap();
        for (rel, body) in inside {
            w.start_file(format!("overrides/{rel}"), opts()).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[tokio::test]
    async fn the_set_becomes_the_hosts_and_the_friends_own_things_stay() {
        let (fx, origin) = Fx::new().await;
        let new = fx.linked("new.jar", "p-new", b"new").await;
        fx.apply(
            &origin,
            vec![new.clone()],
            &[("mods/inside.jar", b"inside"), ("config/a.toml", b"two")],
            false,
        )
        .await
        .unwrap();

        assert_eq!(fx.read("mods/old.jar"), None);
        assert_eq!(fx.read("mods/new.jar").as_deref(), Some("new"));
        assert_eq!(fx.read("mods/inside.jar").as_deref(), Some("inside"));
        assert_eq!(fx.read("config/a.toml").as_deref(), Some("two"));
        for (rel, body) in [
            ("mods/own.jar", "own"),
            ("options.txt", "mine"),
            ("saves/World/level.dat", "world"),
        ] {
            assert_eq!(fx.read(rel).as_deref(), Some(body), "{rel}");
        }
        assert!(fx.binned().is_empty(), "{:?}", fx.binned());

        // A jar from the file has its row at once: no "changed outside" notice.
        let rows = installed::list(fx.root()).await.unwrap();
        assert!(rows.iter().any(|m| m.sha1 == sha(b"inside")));

        let now = installed::get_pack_origin(fx.root())
            .await
            .unwrap()
            .unwrap();
        let mut files: Vec<_> = now.files.iter().map(|f| f.filename.as_str()).collect();
        files.sort_unstable();
        assert_eq!(files, ["inside.jar", "new.jar"]);
        let share = now.share.unwrap();
        assert_eq!((share.share_id.as_str(), share.revision), ("id", 2));
        assert_eq!(
            share.baseline["config/a.toml"],
            content_hash("config/a.toml", b"two")
        );

        let inst =
            crate::instances::store::read_instance_json(&fx.root().join("instance.json")).unwrap();
        assert_eq!(inst.mrpack_version.as_deref(), Some("2027.1.2"));
        assert_eq!(inst.loader_version.as_deref(), Some("0.16.9"));
        assert_eq!(inst.mrpack_version_id, None);
        // What later files are matched by, and the name the user sees.
        assert_eq!(inst.mrpack_name.as_deref(), Some("Ann's"));
        assert_eq!(inst.name, "From Ann");
    }

    #[tokio::test]
    async fn the_window_names_what_the_file_would_change() {
        let (fx, origin) = Fx::new().await;
        fx.write("config/a.toml", b"mine");
        let before = fx.tree();
        let new = fx.linked("new.jar", "p-new", b"new").await;
        let d = fx
            .describe(
                &origin,
                2,
                vec![new],
                &[
                    ("mods/inside.jar", b"inside"),
                    ("mods/own.jar", b"own"),
                    ("config/a.toml", b"two"),
                    ("config/new.toml", b"n"),
                ],
            )
            .await;
        assert_eq!(d.added, ["new.jar", "inside.jar"]);
        assert_eq!(d.removed, ["old.jar"]);
        assert!(d.updated.is_empty() && d.replaces_own.is_empty());
        // own.jar lies in the file too, but it is here already: nothing is taken.
        assert_eq!(d.inside, ["inside.jar"]);
        assert_eq!((d.settings_taken, d.settings_conflicts), (1, 1));
        let bump = d.version_bump.unwrap();
        assert_eq!(bump.new_loader_version.as_deref(), Some("0.16.9"));
        assert!(!d.older && !d.same);
        assert_eq!(d.sha256, "sum");
        assert_eq!(fx.tree(), before, "looking changes nothing");
    }

    #[tokio::test]
    async fn a_linked_file_is_shown_by_its_own_name_not_by_a_claimed_one() {
        let (fx, origin) = Fx::new().await;
        let claimed = ModpackFile {
            name: "Just Enough Items".into(),
            ..fx.linked("other.jar", "p-new", b"new").await
        };
        let d = fx.describe(&origin, 2, vec![claimed], &[]).await;
        assert_eq!(d.added, ["other.jar"]);
    }

    #[tokio::test]
    async fn the_cap_counts_jars_and_settings_together() {
        let (fx, origin) = Fx::new().await;
        let summary = fx.summary(2, vec![]);
        let archive = archive(&[("mods/inside.jar", b"inside"), ("config/a.toml", b"two")]);
        let c = Compare {
            data_dir: fx.data.path(),
            inst_root: fx.root(),
            scan_cache: None,
            summary: &summary,
            includes: BOTH,
            archive: &archive,
            old_origin: &origin,
        };
        assert!(compare_within(&c, &nop(), 9).await.is_ok());
        for cap in [8, 5] {
            assert!(
                matches!(
                    compare_within(&c, &nop(), cap).await,
                    Err(Error::FriendFileInvalid { .. })
                ),
                "{cap}"
            );
        }
    }

    #[tokio::test]
    async fn a_linked_folder_is_named_and_nothing_changes() {
        let (fx, origin) = Fx::new().await;
        let elsewhere = TempDir::new().unwrap();
        std::fs::write(elsewhere.path().join("a.toml"), b"one").unwrap();
        let config = txn::content_path(fx.root(), "config");
        std::fs::remove_dir_all(&config).unwrap();
        crate::content_root::test_links::link_dir(elsewhere.path(), &config);
        let err = fx
            .apply(&origin, vec![], &[("config/a.toml", b"two")], false)
            .await
            .err()
            .unwrap();
        let Error::ModpackUpdateRolledBack { cause, .. } = &err else {
            panic!("{err:?}");
        };
        assert_eq!(
            **cause,
            Error::FriendFolderLinked {
                folder: "config".into()
            }
        );
        assert_eq!(
            std::fs::read(elsewhere.path().join("a.toml")).unwrap(),
            b"one"
        );
        assert_eq!(fx.read("mods/old.jar").as_deref(), Some("old"));
    }

    /// Only the user's own files are worth a word; the set's may just stay.
    #[tokio::test]
    async fn old_files_of_the_set_that_cannot_be_deleted_are_not_the_users() {
        let gone = TempDir::new().unwrap().path().join("never-there");
        let recycle: Arc<RecycleFn> = Arc::new(|_| panic!("the Recycle Bin is not asked"));
        assert_eq!(
            dispose(KeptAside::Moved(gone), HashSet::new(), recycle).await,
            None
        );
    }

    #[tokio::test]
    async fn the_same_file_again_and_an_older_one_are_told_apart() {
        let (fx, origin) = Fx::new().await;
        let old = fx.linked("old.jar", "p-old", b"old").await;
        let config: &[(&str, &[u8])] = &[("config/a.toml", b"one")];
        fx.apply(&origin, vec![old.clone()], config, false)
            .await
            .unwrap();
        let now = installed::get_pack_origin(fx.root())
            .await
            .unwrap()
            .unwrap();
        let same = fx.describe(&now, 2, vec![old.clone()], config).await;
        assert!(same.same && !same.older);
        // A mod was deleted since: the same file has something to put back.
        let without = fx
            .describe(&now, 2, vec![old.clone()], &[("mods/x.jar", b"x")])
            .await;
        assert!(!without.same);
        let older = fx.describe(&now, 1, vec![old], config).await;
        assert!(older.older && !older.same);
    }

    #[tokio::test]
    async fn a_step_that_fails_leaves_every_file_as_it_was() {
        let (fx, origin) = Fx::new().await;
        // In the way of a folder the new settings need: a file with its name.
        fx.write("config/b.toml", b"k");
        let before = fx.tree();
        let good = fx.linked("new.jar", "p-new", b"new").await;
        let gone = fx.unserved("gone.jar", "p-gone", b"gone");
        let inside: &[(&str, &[u8])] = &[("mods/inside.jar", b"inside"), ("config/a.toml", b"two")];
        let blocked: &[(&str, &[u8])] = &[
            ("mods/inside.jar", b"inside"),
            ("config/a.toml", b"two"),
            ("config/b.toml/c.toml", b"b"),
        ];

        for (links, inside) in [
            (vec![good.clone(), gone], inside),
            (vec![good.clone()], blocked),
        ] {
            let err = fx.apply(&origin, links, inside, true).await.err().unwrap();
            // The last step is the one that fails: jars and a setting are in
            // place by then. Elsewhere the comparison already meets the file.
            if cfg!(windows) && std::ptr::eq(inside, blocked) {
                assert!(
                    matches!(err, Error::ModpackUpdateRolledBack { .. }),
                    "{err:?}"
                );
            }
            assert_eq!(fx.tree(), before);
            assert!(fx.binned().is_empty());
        }
    }

    #[tokio::test]
    async fn a_name_held_by_the_friends_file_refuses_before_anything_moves() {
        let (fx, origin) = Fx::new().await;
        let before = fx.tree();
        let clash = fx.linked("own.jar", "p-other", b"another mod").await;
        let err = fx.apply(&origin, vec![clash], &[], false).await.err();
        assert!(
            matches!(&err, Some(Error::FriendNameTaken { filename }) if filename == "own.jar"),
            "{err:?}"
        );
        assert_eq!(fx.tree(), before);
    }

    #[tokio::test]
    async fn settings_both_sides_changed_follow_the_tick() {
        for (take, left, binned) in [
            (false, "mine", vec![]),
            (true, "two", vec![("config/a.toml", "mine")]),
        ] {
            let (fx, origin) = Fx::new().await;
            fx.write("config/a.toml", b"mine");
            fx.apply(&origin, vec![], &[("config/a.toml", b"two")], take)
                .await
                .unwrap();
            assert_eq!(fx.read("config/a.toml").as_deref(), Some(left));
            let got = fx.binned();
            let got: Vec<_> = got.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            assert_eq!(got, binned);
        }
    }

    #[tokio::test]
    async fn a_mod_the_friend_switched_off_stays_off_however_it_travels() {
        for from_the_file in [false, true] {
            let (fx, origin) = Fx::new().await;
            install::disable(fx.root(), &sha(b"old")).await.unwrap();
            // The same bytes, now inside the file; or a new build by link.
            let (links, inside): (Vec<ModpackFile>, Vec<(&str, &[u8])>) = if from_the_file {
                (vec![], vec![("mods/old-renamed.jar", b"old")])
            } else {
                (
                    vec![fx.linked("old-2.jar", "p-old", b"old 2").await],
                    vec![],
                )
            };
            fx.apply(&origin, links, &inside, false).await.unwrap();
            let rows = installed::list(fx.root()).await.unwrap();
            let on: Vec<_> = rows
                .iter()
                .filter(|m| m.enabled)
                .map(|m| &m.filename)
                .collect();
            assert_eq!(on, ["own.jar"]);
            assert_eq!(rows.len(), 2, "{rows:?}");
        }
    }

    #[tokio::test]
    async fn another_instance_sharing_the_jar_keeps_its_bytes() {
        let (fx, origin) = Fx::new().await;
        let other = TempDir::new().unwrap();
        let twin = other.path().join("old.jar");
        std::fs::hard_link(txn::content_path(fx.root(), "mods/old.jar"), &twin).unwrap();
        fx.apply(
            &origin,
            vec![],
            &[("mods/old.jar", b"host's own build")],
            false,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&twin).unwrap(), b"old");
        assert_eq!(fx.read("mods/old.jar").as_deref(), Some("host's own build"));
    }
}
