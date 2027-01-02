//! A server that refused the player over mods: what it named, what can be done
//! about each, and, for an own server, the comparison of both sides.

use super::*;

use crate::error::{Error, Result};
use crate::logs::diagnose::server_fix::{self, RefusedMod};
use crate::logs::diagnose::server_mods::{parse_refusal, Address, Named};
use crate::mods::cited_resolve::{ResolveTier, WantedMod};
use crate::mods::mod_lookup::{self, known_jars, KnownJar};
use crate::mods::preflight::ParsedInstance;
use crate::servers_runtime::compare::{self, ModDifference};
use crate::servers_runtime::installed::ServerInstalledRecord;
use crate::servers_runtime::match_client::{self, MatchChange};
use crate::servers_runtime::own_address;
use crate::servers_runtime::schema::{ServerCore, ServerFile};

/// Log tail the diagnoser reads; the refusal is read from the same bytes.
const REFUSAL_READ_CAP: u64 = 1024 * 1024;
/// History rows looked through for a mod switched on after the refusal.
const HISTORY_ROWS: usize = 500;

#[derive(Debug, Clone, Serialize, Type)]
pub struct OwnServer {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ServerRefusal {
    /// Set when the address is one of the user's own servers.
    pub own_server: Option<OwnServer>,
    /// The mods the server named that still need something done.
    pub mods: Vec<RefusedMod>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ServerComparison {
    pub server_name: String,
    pub result: CompareResult,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompareResult {
    /// Another Minecraft version or another family of loaders: a list of mods
    /// would not help.
    OtherPlatform {
        server_mc: String,
        server_loader: ServerCore,
        profile_mc: String,
        profile_loader: LoaderKind,
    },
    Compared {
        difference: ModDifference,
    },
}

/// What the log at `path` says about a refused join and what is left to do about
/// it now. `None` when it holds no refusal over mods.
#[tauri::command]
#[specta::specta]
pub async fn read_server_refusal(
    app: tauri::AppHandle,
    instance_id: String,
    path: String,
) -> Result<Option<ServerRefusal>> {
    let path = allowed_log(&app, &instance_id, &path)?;
    server_refusal_at(&app, &instance_id, &path).await
}

/// Look for the named mods on Modrinth and CurseForge, one answer per entry of
/// `wanted`, in its order.
#[tauri::command]
#[specta::specta]
pub async fn resolve_refused_mods(
    app: tauri::AppHandle,
    instance_id: String,
    wanted: Vec<WantedMod>,
) -> Result<Vec<ResolveTier>> {
    crate::network::throttle::with_interactive(async move {
        let (mc, loader) = read_active_mc_and_loader(&app, &instance_id)?;
        let modrinth = platform_for(ModSource::Modrinth);
        let curseforge = platform_for(ModSource::Curseforge);
        let mut out = Vec::with_capacity(wanted.len());
        for w in &wanted {
            out.push(
                crate::mods::cited_resolve::resolve(
                    w,
                    &mc,
                    loader,
                    modrinth.as_ref(),
                    curseforge.as_ref(),
                )
                .await,
            );
        }
        Ok(out)
    })
    .await
}

/// Compare the mods of a profile with the mods of an own server. `log_path` is the
/// log of a refused join: the mods it names are marked and come first.
#[tauri::command]
#[specta::specta]
pub async fn server_compare_mods(
    app: tauri::AppHandle,
    instance_id: String,
    server_id: String,
    log_path: Option<String>,
) -> Result<ServerComparison> {
    let named = match log_path {
        Some(p) => {
            let path = allowed_log(&app, &instance_id, &p)?;
            read_refusal(&path)?.map(|r| r.1).unwrap_or_default()
        }
        None => Vec::new(),
    };
    let base = data_dir(&app)?;
    let server = crate::servers_runtime::store::read_server_json(
        &crate::paths::server_paths(&base, &server_id).json,
    )?;
    let instance = crate::instances::read_instance(&app, &instance_id)?;
    let family = crate::mods::local::instance_family;
    let same_platform = server
        .loader
        .as_loader_kind()
        .filter(|l| {
            server.mc_version == instance.mc_version && family(*l) == family(instance.loader)
        })
        .filter(|_| server.loader.mod_capable());
    let Some(server_loader) = same_platform else {
        return Ok(ServerComparison {
            server_name: server.name,
            result: CompareResult::OtherPlatform {
                server_mc: server.mc_version,
                server_loader: server.loader,
                profile_mc: instance.mc_version,
                profile_loader: instance.loader,
            },
        });
    };

    let by_title = named.iter().any(|n| n.id.is_none());
    let (parsed, profile) = profile_jars(&app, &instance_id, by_title).await?;
    let server_mods = crate::paths::server_paths(&base, &server_id).mods;
    let on_server = server_jars(&app, &server, server_loader, &server_mods, by_title).await?;

    let mut difference = compare::compare(&profile, &on_server, &named);
    let mut sides = std::collections::HashMap::new();
    let profile_mods = crate::mods::installed::mods_dir(&instance_root(&app, &instance_id)?);
    let one_sided = difference
        .missing
        .iter()
        .map(|m| (&server_mods, &on_server, &m.server_sha1))
        .chain(
            difference
                .extra
                .iter()
                .map(|m| (&profile_mods, &profile, &m.sha1)),
        );
    for (dir, jars, sha1) in one_sided {
        let Some(jar) = jars.iter().find(|j| j.sha1 == *sha1) else {
            continue;
        };
        // No bytes: the side is not known, and the mod stays in its list.
        if let Some(bytes) = crate::mods::local::read_jar_for(dir, &jar.filename).await {
            sides.insert(
                sha1.clone(),
                crate::mods::local::read_jar_environment(&bytes),
            );
        }
    }
    compare::drop_one_sided(&mut difference, &sides);
    let mut titles = std::collections::HashMap::new();
    let shown = difference
        .missing
        .iter()
        .map(|m| (&server_mods, &on_server, &m.server_sha1))
        .chain(
            difference
                .different
                .iter()
                .map(|m| (&profile_mods, &profile, &m.old_sha1)),
        )
        .chain(
            difference
                .extra
                .iter()
                .map(|m| (&profile_mods, &profile, &m.sha1)),
        );
    for (dir, jars, sha1) in shown {
        let Some(jar) = jars.iter().find(|j| j.sha1 == *sha1 && j.named_by_file()) else {
            continue;
        };
        if let Some(title) = mod_lookup::title(dir, &jar.filename).await {
            titles.insert(sha1.clone(), title);
        }
    }
    compare::give_titles(&mut difference, &titles);
    for extra in &mut difference.extra {
        extra.needed_by = server_fix::needed_by(&parsed, &extra.sha1)?;
    }
    Ok(ServerComparison {
        server_name: server.name,
        result: CompareResult::Compared { difference },
    })
}

/// Bring the profile in line with an own server and record the history.
pub(super) async fn match_server(
    app: &tauri::AppHandle,
    instance_id: &str,
    server_id: &str,
    change: &MatchChange,
) -> Result<()> {
    let base = data_dir(app)?;
    let server = crate::servers_runtime::store::read_server_json(
        &crate::paths::server_paths(&base, server_id).json,
    )?;
    let server_mods = crate::paths::server_paths(&base, server_id).mods;
    let root = instance_root(app, instance_id)?;
    let records = server_records(&server_mods).await?;
    let history = match_client::apply(&root, &server.name, &server_mods, &records, change).await?;
    for event in history {
        crate::journal::record(&root, event);
    }
    Ok(())
}

/// A log of this instance, or an error for any other path.
fn allowed_log(app: &tauri::AppHandle, instance_id: &str, path: &str) -> Result<PathBuf> {
    let roots = crate::logs::files::allowed_roots(app, instance_id)?;
    let path = PathBuf::from(path);
    crate::logs::files::assert_under_allowed_roots(&path, &roots)?;
    Ok(path)
}

fn read_refusal(path: &std::path::Path) -> Result<Option<(Option<Address>, Vec<Named>)>> {
    let log = crate::logs::read::read_with_cap(path, REFUSAL_READ_CAP)?;
    Ok(parse_refusal(&log).map(|r| (r.address, r.mods)))
}

/// The refusal in the log at `path`, with what is left to do about it.
pub(super) async fn server_refusal_at(
    app: &tauri::AppHandle,
    instance_id: &str,
    path: &std::path::Path,
) -> Result<Option<ServerRefusal>> {
    let Some((address, named)) = read_refusal(path)? else {
        return Ok(None);
    };
    let own_server = match address {
        Some(a) => own_server(app, a).await?,
        None => None,
    };
    let mods = if named.is_empty() {
        Vec::new()
    } else {
        let by_title = named.iter().any(|n| n.id.is_none());
        let (parsed, jars) = profile_jars(app, instance_id, by_title).await?;
        let root = instance_root(app, instance_id)?;
        let changed = match std::fs::metadata(path).and_then(|m| m.modified()) {
            Ok(at) => {
                let history = crate::journal::read(&root, HISTORY_ROWS)?;
                server_fix::changed_since(&jars, &history, at.into())
            }
            // Then nothing counts as changed since, and every mod stays listed.
            Err(e) => {
                crate::diag!("[server mods] no time of {}: {e}", path.display());
                Default::default()
            }
        };
        server_fix::plan(&named, &jars, &parsed, &changed)?
    };
    Ok(Some(ServerRefusal { own_server, mods }))
}

/// The own server with mods behind `address`.
async fn own_server(app: &tauri::AppHandle, address: Address) -> Result<Option<OwnServer>> {
    let base = data_dir(app)?;
    tokio::task::spawn_blocking(move || {
        let candidates: Vec<own_address::Candidate> =
            crate::servers_runtime::store::list_all(&base)?
                .into_iter()
                .filter(|s| s.loader.mod_capable())
                .filter_map(|s| {
                    let runtime = crate::paths::server_paths(&base, &s.id).runtime;
                    let port = own_address::port(std::fs::read_to_string(
                        runtime.join("server.properties"),
                    ));
                    match port {
                        Ok(port) => Some(own_address::Candidate {
                            port,
                            running: crate::servers_runtime::runtime::is_running(&s.id),
                            id: s.id,
                            name: s.name,
                        }),
                        // Its port is unknown, so nothing says it is the one joined.
                        Err(e) => {
                            crate::diag!("[server mods] no port of server {}: {e}", s.id);
                            None
                        }
                    }
                })
                .collect();
        // Asking for this computer's addresses starts a program, so only when a
        // server could be behind one.
        let lan = if own_address::is_loopback(&address.host)
            || !candidates.iter().any(|c| c.port == address.port)
        {
            Vec::new()
        } else {
            crate::process::local_ipv4_addresses()
        };
        Ok(
            own_address::pick(&address.host, address.port, &lan, &candidates).map(|c| OwnServer {
                id: c.id.clone(),
                name: c.name.clone(),
            }),
        )
    })
    .await
    .map_err(|e| Error::io("<own_server>", format!("join: {e}")))?
}

async fn profile_jars(
    app: &tauri::AppHandle,
    instance_id: &str,
    by_title: bool,
) -> Result<(ParsedInstance, Vec<KnownJar>)> {
    let root = instance_root(app, instance_id)?;
    let instance = crate::instances::read_instance(app, instance_id)?;
    let rows = crate::mods::installed::list(&root).await?;
    let mods_dir = crate::mods::installed::mods_dir(&root);
    let titles = if by_title {
        mod_lookup::titles(&mods_dir, &rows).await
    } else {
        Default::default()
    };
    let parsed = crate::mods::preflight::parse_rows(
        &mods_dir,
        rows.clone(),
        jar_scan_cache_path(app).as_deref(),
        instance.loader,
        &instance.mc_version,
        instance.loader_version.as_deref(),
    )
    .await;
    let jars = known_jars(&parsed, &rows, &titles);
    Ok((parsed, jars))
}

async fn server_records(mods: &std::path::Path) -> Result<Vec<ServerInstalledRecord>> {
    let mods = mods.to_path_buf();
    // Off the executor: hashes every jar the first time.
    tokio::task::spawn_blocking(move || {
        Ok(crate::servers_runtime::installed::reconcile_on_list(&mods)?
            .into_iter()
            .filter(|e| e.enabled)
            .map(|e| e.record)
            .collect())
    })
    .await
    .map_err(|e| Error::io("<server_records>", format!("join: {e}")))?
}

/// The jars the server loads, read by the reader of a profile's.
async fn server_jars(
    app: &tauri::AppHandle,
    server: &ServerFile,
    loader: LoaderKind,
    mods: &std::path::Path,
    by_title: bool,
) -> Result<Vec<KnownJar>> {
    let records = server_records(mods).await?;
    let rows: Vec<InstalledMod> = records
        .iter()
        .map(|r| match_client::row_for(r, None))
        .collect();
    let titles = if by_title {
        mod_lookup::titles(mods, &rows).await
    } else {
        Default::default()
    };
    let parsed = crate::mods::preflight::parse_rows(
        mods,
        rows.clone(),
        jar_scan_cache_path(app).as_deref(),
        loader,
        &server.mc_version,
        server.loader_version.as_deref(),
    )
    .await;
    Ok(known_jars(&parsed, &rows, &titles))
}
