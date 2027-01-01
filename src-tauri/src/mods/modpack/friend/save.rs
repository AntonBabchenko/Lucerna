//! Writing a friend's file (spec §3).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::instances::schema::{InstanceFile, LoaderKind};
use crate::mods::modpack::export::assembly::{
    collect_dir_entries, hash_file, write_archive, ZipEntry, ZipSource,
};
use crate::mods::modpack::export::manifest::{build_mrpack_index, MrpackRef};
use crate::mods::modpack::export::{ExportMetadata, ModpackExportProgress, ProgressSink};
use crate::mods::modpack::friend::format::{
    CfItem, FriendEntry, Includes, ENTRY_NAME, FORMAT_VERSION,
};
use crate::mods::modpack::friend::is_connection_config;
use crate::mods::modpack::friend::state::{self, LastShare, SharedMod};
use crate::mods::modpack::friend::travel::{self, Travel};
use crate::mods::modpack::overrides;
use crate::mods::platform::InstalledMod;

/// Settings and scripts. Scripts always go: they can register items, and a
/// friend without them could not join.
const SETTINGS_DIRS: [&str; 4] = ["config", "defaultconfigs", "kubejs", "scripts"];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, specta::Type)]
pub struct FriendSaveOptions {
    pub include_resourcepacks: bool,
    pub include_shaderpacks: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct FriendSaveOutcome {
    pub path: String,
    /// Mods whose jars lie in the file itself, by name.
    pub inside: Vec<String>,
    /// `false`: the file is good, but Lucerna will not be able to say what
    /// changed since.
    pub remembered: bool,
}

/// Where to ask about mods.
#[derive(Debug, Clone, Copy)]
pub struct Sites<'a> {
    pub modrinth: &'a str,
    pub curseforge: &'a str,
    pub curseforge_key: Option<&'a str>,
}

/// The local day (`2027-01-01`) and the moment, of one clock reading.
#[derive(Debug, Clone, Copy)]
pub struct Now<'a> {
    pub day: &'a str,
    pub unix_ms: f64,
}

/// Write the file for `inst` at `dest`. `mods` is the whole reconciled list. An
/// earlier file at `dest` stays as it is unless this one is complete.
#[allow(clippy::too_many_arguments)]
pub async fn save(
    instance_root: &Path,
    inst: &InstanceFile,
    mods: &[InstalledMod],
    opts: FriendSaveOptions,
    dest: &Path,
    now: Now<'_>,
    sites: Sites<'_>,
    progress: &ProgressSink<'_>,
) -> Result<FriendSaveOutcome, Error> {
    let mc_dir = instance_root.join(".minecraft");
    let folders = folders(opts);
    // A folder that cannot be read fails now, before the network is asked.
    for dir in &folders {
        crate::content_root::has_content(&mc_dir.join(dir), crate::content_root::Expect::Dir)?;
    }

    let mods: Vec<InstalledMod> = mods
        .iter()
        .filter(|m| travel::travels(m))
        .cloned()
        .collect();
    progress(ModpackExportProgress::Resolving {
        current: 0,
        total: mods.len() as u32,
    });
    let ways = travel::resolve(
        &mods,
        sites.modrinth,
        sites.curseforge,
        sites.curseforge_key,
    )
    .await?;

    let numbered = state::next_revision(instance_root).await?;
    let version = state::version_label(now.day, numbered.last.as_ref().map(|l| l.version.as_str()));

    progress(ModpackExportProgress::Writing);
    let shared: Vec<SharedMod> = mods
        .iter()
        .map(|m| SharedMod {
            sha1: m.sha1.to_ascii_lowercase(),
            name: m.name.clone(),
            source: m.source,
            project_id: m.project_id.clone(),
        })
        .collect();
    let inside = mods
        .iter()
        .zip(&ways)
        .filter(|(_, way)| **way == Travel::Inside)
        .map(|(m, _)| m.name.clone())
        .collect();
    let job = Job {
        mc_dir,
        folders,
        mods: mods.into_iter().zip(ways).collect(),
        meta: ExportMetadata {
            name: inst.name.clone(),
            version: version.clone(),
            author: String::new(),
            summary: String::new(),
        },
        mc_version: inst.mc_version.clone(),
        loader: inst.loader,
        loader_version: inst.loader_version.clone(),
        entry: FriendEntry {
            format_version: FORMAT_VERSION,
            share_id: numbered.share_id,
            revision: numbered.revision,
            created_unix_ms: now.unix_ms,
            includes: Includes {
                resourcepacks: opts.include_resourcepacks,
                shaderpacks: opts.include_shaderpacks,
            },
            curseforge: Vec::new(),
        },
    };
    let target = dest.to_path_buf();
    tokio::task::spawn_blocking(move || write(job, &target))
        .await
        .map_err(|e| failed(format!("write task panicked: {e}")))??;

    let last = LastShare {
        at_unix_ms: now.unix_ms,
        version,
        mc_version: inst.mc_version.clone(),
        loader: inst.loader,
        loader_version: inst.loader_version.clone(),
        mods: shared,
    };
    // The file is in place and good; only "what changed since" is lost, and the
    // window says so.
    let remembered = match state::record_last(instance_root, last).await {
        Ok(()) => true,
        Err(e) => {
            crate::diag!("[friend] the saved file could not be remembered: {e}");
            false
        }
    };
    let path = dest.display().to_string();
    progress(ModpackExportProgress::Done { path: path.clone() });
    Ok(FriendSaveOutcome {
        path,
        inside,
        remembered,
    })
}

/// Everything the blocking part needs.
struct Job {
    mc_dir: PathBuf,
    folders: Vec<&'static str>,
    mods: Vec<(InstalledMod, Travel)>,
    meta: ExportMetadata,
    mc_version: String,
    loader: LoaderKind,
    loader_version: Option<String>,
    entry: FriendEntry,
}

fn folders(opts: FriendSaveOptions) -> Vec<&'static str> {
    let mut dirs = SETTINGS_DIRS.to_vec();
    if opts.include_resourcepacks {
        dirs.push("resourcepacks");
    }
    if opts.include_shaderpacks {
        dirs.push("shaderpacks");
    }
    dirs
}

/// What the friend's Lucerna takes from a file (`overrides`): said now, to the
/// one who can change it, not to the friend later.
fn check_sizes(files: &[(String, u64)], each: u64, all: u64) -> Result<(), Error> {
    if let Some((file, _)) = files.iter().find(|(_, size)| *size > each) {
        return Err(Error::FriendFilePartTooBig { file: file.clone() });
    }
    if files.iter().map(|(_, size)| *size).sum::<u64>() > all {
        return Err(Error::FriendFileTooBig);
    }
    Ok(())
}

/// Build the archive beside `dest` and rename it into place.
fn write(mut job: Job, dest: &Path) -> Result<(), Error> {
    let mut refs: Vec<MrpackRef> = Vec::new();
    let mut entries: Vec<ZipEntry> = Vec::new();
    for (m, way) in &job.mods {
        let jar = job.mc_dir.join("mods").join(&m.filename);
        let (sha1, sha512, size) = hash_file(&jar)?;
        // The sites were asked about the listed bytes.
        if !sha1.eq_ignore_ascii_case(&m.sha1) {
            return Err(failed(format!(
                "{} changed while it was being saved",
                m.filename
            )));
        }
        let path = format!("mods/{}", m.filename);
        match way {
            Travel::Index { url } => refs.push(MrpackRef {
                path,
                sha1,
                sha512,
                url: url.clone(),
                size,
            }),
            Travel::Curseforge {
                url,
                project_id,
                file_id,
            } => job.entry.curseforge.push(CfItem {
                path,
                sha1,
                size: size as f64,
                url: url.clone(),
                project_id: project_id.clone(),
                file_id: file_id.clone(),
                name: m.name.clone(),
            }),
            Travel::Inside => entries.push(ZipEntry {
                archive_path: format!("overrides/{path}"),
                source: ZipSource::File(jar),
            }),
        }
    }
    for dir in &job.folders {
        entries.extend(
            collect_dir_entries(&job.mc_dir.join(dir), &format!("overrides/{dir}"))?
                .into_iter()
                .filter(|e| {
                    !e.archive_path
                        .strip_prefix("overrides/")
                        .is_some_and(is_connection_config)
                }),
        );
    }
    let mut sizes = Vec::new();
    for e in &entries {
        if let ZipSource::File(path) = &e.source {
            let size = std::fs::metadata(path)
                .map_err(|err| Error::io(path.display().to_string(), err))?
                .len();
            let rel = e
                .archive_path
                .strip_prefix("overrides/")
                .unwrap_or(&e.archive_path);
            sizes.push((rel.to_string(), size));
        }
    }
    check_sizes(&sizes, overrides::PER_FILE_CAP, overrides::AGGREGATE_CAP)?;
    let index = build_mrpack_index(
        &job.meta,
        &job.mc_version,
        job.loader,
        job.loader_version.as_deref(),
        &refs,
    )
    .map_err(|e| failed(e.to_string()))?;
    let entry = serde_json::to_vec_pretty(&job.entry).map_err(|e| failed(e.to_string()))?;
    for (name, bytes) in [
        ("modrinth.index.json", index.into_bytes()),
        (ENTRY_NAME, entry),
    ] {
        entries.push(ZipEntry {
            archive_path: name.into(),
            source: ZipSource::Bytes(bytes),
        });
    }

    let mut part = dest.as_os_str().to_owned();
    part.push(format!(".part-{}", crate::instances::ids::new_id()));
    let part = PathBuf::from(part);
    let done = write_archive(&part, &entries).and_then(|()| {
        std::fs::rename(&part, dest).map_err(|e| Error::io(dest.display().to_string(), e))
    });
    if done.is_err() {
        match std::fs::remove_file(&part) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => crate::diag!("[friend] {} was left behind: {e}", part.display()),
        }
    }
    done
}

fn failed(details: impl Into<String>) -> Error {
    Error::ModpackExportFailed {
        details: details.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::modpack::friend::format;
    use crate::mods::platform::ModSource;
    use sha1::{Digest, Sha1};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const LINK: &str = "https://edge.forgecdn.net/files/5101/66/cf.jar";
    const NOW: Now<'static> = Now {
        day: "2027-01-01",
        unix_ms: 5.0,
    };
    const ALL: FriendSaveOptions = FriendSaveOptions {
        include_resourcepacks: true,
        include_shaderpacks: true,
    };

    fn instance() -> InstanceFile {
        serde_json::from_value(serde_json::json!({
            "id": "i", "name": "", "mc_version": "", "loader": "vanilla", "loader_version": null,
            "max_heap_mb": 4096, "extra_jvm_args": "", "created_unix_ms": 0.0
        }))
        .unwrap()
    }

    fn sha(body: &[u8]) -> String {
        hex::encode(Sha1::digest(body))
    }

    struct Fx {
        server: MockServer,
        dir: tempfile::TempDir,
        _seam: crate::test_seam::SeamScope,
    }

    impl Fx {
        async fn new() -> Self {
            Fx {
                _seam: crate::test_seam::scope(&[(
                    "LUCERNA_EXTRA_ALLOWED_HOSTS",
                    "127.0.0.1, localhost",
                )]),
                server: crate::mods::modpack::friend::test_site().await,
                dir: tempfile::tempdir().unwrap(),
            }
        }
        async fn answers(&self, modrinth: ResponseTemplate) {
            Mock::given(method("POST"))
                .and(path("/v2/version_files"))
                .respond_with(modrinth)
                .mount(&self.server)
                .await;
            Mock::given(method("POST"))
                .and(path("/v1/mods/files"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "data": [{ "id": 5_101_066, "downloadUrl": LINK,
                               "hashes": [{ "value": sha(b"cf"), "algo": 1 }] }]
                })))
                .mount(&self.server)
                .await;
        }
        fn known() -> ResponseTemplate {
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                sha(b"mr"): { "files": [{ "url": "https://cdn.modrinth.com/data/P/versions/V/mr.jar",
                                          "hashes": { "sha1": sha(b"mr") } }] }
            }))
        }
        fn root(&self) -> PathBuf {
            self.dir.path().join("inst")
        }
        fn dest(&self) -> PathBuf {
            self.dir.path().join("set.mrpack")
        }
        fn put(&self, rel: &str, body: &[u8]) {
            let p = self.root().join(".minecraft").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        fn jar(
            &self,
            name: &str,
            body: &[u8],
            ids: Option<(ModSource, &str, &str)>,
        ) -> InstalledMod {
            self.put(&format!("mods/{name}"), body);
            InstalledMod {
                filename: name.trim_end_matches(".disabled").into(),
                sha1: sha(body),
                source: ids.map(|i| i.0),
                project_id: ids.map(|i| i.1.into()),
                version_id: ids.map(|i| i.2.into()),
                name: format!("Mod {name}"),
                version_number: None,
                installed_at: "2027-01-01T00:00:00Z".into(),
                enabled: !name.ends_with(".disabled"),
                enrich_attempted: false,
                requires: vec![],
            }
        }
        async fn save(
            &self,
            mods: &[InstalledMod],
            opts: FriendSaveOptions,
        ) -> Result<FriendSaveOutcome, Error> {
            let inst = InstanceFile {
                name: "Our world".into(),
                mc_version: "26.2".into(),
                loader: LoaderKind::Fabric,
                loader_version: Some("0.19.3".into()),
                ..instance()
            };
            let uri = self.server.uri();
            save(
                &self.root(),
                &inst,
                mods,
                opts,
                &self.dest(),
                NOW,
                Sites {
                    modrinth: &uri,
                    curseforge: &uri,
                    curseforge_key: Some("k"),
                },
                &|_| {},
            )
            .await
        }
        fn names(&self) -> Vec<String> {
            let z = zip::ZipArchive::new(std::fs::File::open(self.dest()).unwrap()).unwrap();
            let mut v: Vec<String> = crate::zip_entry::names(&z)
                .map(|n| n.into_owned())
                .collect();
            v.sort();
            v
        }
        fn leftovers(&self) -> usize {
            std::fs::read_dir(self.dir.path())
                .unwrap()
                .filter(|e| {
                    let n = e.as_ref().unwrap().file_name();
                    n != "inst" && n != "set.mrpack"
                })
                .count()
        }
    }

    #[tokio::test]
    async fn the_file_holds_the_set_and_nothing_else() {
        let fx = Fx::new().await;
        fx.answers(Fx::known()).await;
        let mods = [
            fx.jar("mr.jar", b"mr", None),
            fx.jar(
                "cf.jar",
                b"cf",
                Some((ModSource::Curseforge, "1", "5101066")),
            ),
            fx.jar("own.jar", b"own", None),
            fx.jar("off.jar.disabled", b"off", None),
            fx.jar(
                "lan.jar",
                b"lan",
                Some((ModSource::Modrinth, "RTWpcTBp", "v")),
            ),
        ];
        for rel in [
            "config/a.toml",
            "config/e4all/profiles.json",
            "config/E4mc.toml",
            "config/mcwifipnp.json",
            "defaultconfigs/b.toml",
            "kubejs/startup_scripts/c.js",
            "scripts/d.zs",
            "resourcepacks/r.zip",
            "shaderpacks/s.zip",
            "saves/W/level.dat",
            "options.txt",
            "servers.dat",
        ] {
            fx.put(rel, rel.as_bytes());
        }

        let out = fx.save(&mods, ALL).await.unwrap();

        assert_eq!(out.inside, vec!["Mod own.jar"]);
        assert!(out.remembered);
        assert_eq!(
            fx.names(),
            vec![
                "lucerna-share.json",
                "modrinth.index.json",
                "overrides/config/a.toml",
                "overrides/defaultconfigs/b.toml",
                "overrides/kubejs/startup_scripts/c.js",
                "overrides/mods/own.jar",
                "overrides/resourcepacks/r.zip",
                "overrides/scripts/d.zs",
                "overrides/shaderpacks/s.zip",
            ]
        );

        // The reader accepts what the writer wrote.
        let bytes = std::fs::read(fx.dest()).unwrap();
        let entry = format::read(&bytes).unwrap().unwrap();
        let summary = crate::mods::modpack::modrinth::parse(&bytes).unwrap();
        let index: Vec<String> = summary
            .files
            .iter()
            .filter(|f| f.source == ModSource::Modrinth)
            .map(|f| f.install_path.clone())
            .collect();
        assert_eq!(index, vec!["mods/mr.jar"]);
        format::validate(&entry, &index, &fx.names()).unwrap();
        assert_eq!(
            (summary.name.as_str(), summary.version.as_str()),
            ("Our world", "2027-01-01")
        );
        assert_eq!(
            (entry.revision, entry.created_unix_ms, entry.includes),
            (
                1,
                5.0,
                Includes {
                    resourcepacks: true,
                    shaderpacks: true
                }
            )
        );
        assert_eq!(entry.curseforge[0].path, "mods/cf.jar");
        assert_eq!(entry.curseforge[0].size, 2.0);

        // What the card compares with later.
        let last = state::read(&fx.root())
            .await
            .unwrap()
            .unwrap()
            .last
            .unwrap();
        let mut shared: Vec<&str> = last.mods.iter().map(|m| m.name.as_str()).collect();
        shared.sort();
        assert_eq!(shared, vec!["Mod cf.jar", "Mod mr.jar", "Mod own.jar"]);
    }

    #[tokio::test]
    async fn packs_go_only_when_asked() {
        let fx = Fx::new().await;
        fx.answers(Fx::known()).await;
        fx.put("resourcepacks/r.zip", b"r");
        fx.put("shaderpacks/s.zip", b"s");
        fx.save(
            &[],
            FriendSaveOptions {
                include_resourcepacks: false,
                include_shaderpacks: true,
            },
        )
        .await
        .unwrap();
        assert!(!fx.names().iter().any(|n| n.contains("resourcepacks")));
        assert!(fx.names().iter().any(|n| n.contains("shaderpacks")));
        let e = format::read(&std::fs::read(fx.dest()).unwrap())
            .unwrap()
            .unwrap();
        assert!(!e.includes.resourcepacks && e.includes.shaderpacks);
    }

    #[test]
    fn what_a_friend_would_refuse_is_not_saved() {
        let files = [("a".to_string(), 6), ("b".to_string(), 4)];
        check_sizes(&files, 6, 10).unwrap();
        assert_eq!(
            check_sizes(&files, 5, 10),
            Err(Error::FriendFilePartTooBig { file: "a".into() })
        );
        assert_eq!(check_sizes(&files, 6, 9), Err(Error::FriendFileTooBig));
    }

    #[tokio::test]
    async fn a_pack_too_big_for_a_friends_file_stops_the_save() {
        let fx = Fx::new().await;
        fx.answers(Fx::known()).await;
        fx.put("resourcepacks/big.zip", b"");
        std::fs::File::options()
            .write(true)
            .open(fx.root().join(".minecraft/resourcepacks/big.zip"))
            .unwrap()
            .set_len(crate::mods::modpack::overrides::PER_FILE_CAP + 1)
            .unwrap();
        assert_eq!(
            fx.save(&[], ALL).await.unwrap_err(),
            Error::FriendFilePartTooBig {
                file: "resourcepacks/big.zip".into()
            }
        );
        assert!(!fx.dest().exists());
    }

    #[tokio::test]
    async fn a_failed_save_leaves_the_last_file_and_still_moves_the_number_on() {
        let fx = Fx::new().await;
        fx.answers(Fx::known()).await;
        let own = fx.jar("own.jar", b"own", None);
        fx.save(std::slice::from_ref(&own), ALL).await.unwrap();
        let before = std::fs::read(fx.dest()).unwrap();

        // The jar vanished between the listing and the write.
        std::fs::remove_file(fx.root().join(".minecraft/mods/own.jar")).unwrap();
        assert!(fx.save(&[own], ALL).await.is_err());

        assert_eq!(std::fs::read(fx.dest()).unwrap(), before);
        assert_eq!(fx.leftovers(), 0);
        assert_eq!(state::read(&fx.root()).await.unwrap().unwrap().revision, 2);
    }

    #[tokio::test]
    async fn a_site_that_is_down_stops_the_save_before_anything_is_written() {
        let fx = Fx::new().await;
        fx.answers(ResponseTemplate::new(503)).await;
        let own = fx.jar("own.jar", b"own", None);
        assert!(fx.save(&[own], ALL).await.is_err());
        assert!(!fx.dest().exists());
        assert_eq!(state::read(&fx.root()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_jar_that_changed_since_the_listing_is_not_linked() {
        let fx = Fx::new().await;
        fx.answers(Fx::known()).await;
        let m = fx.jar("mr.jar", b"mr", None);
        fx.put("mods/mr.jar", b"other bytes");
        assert!(
            fx.save(&[m], ALL).await.is_err(),
            "a link to other bytes than the host plays with"
        );
    }
}
