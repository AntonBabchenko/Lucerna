//! Mod browser: Modrinth + CurseForge integration.
//!
//! Public API is the [`ModPlatform`] trait (see [`platform`]).
//! Two implementations live under [`modrinth`] and [`curseforge`].
//! The install pipeline lives in [`install`].

pub mod asset_folder;
pub mod asset_local;
pub mod assets;
pub mod cache;
pub mod changelog;
pub mod cited_resolve;
pub mod compat;
pub mod compat_probe;
pub mod cross_ids;
pub mod curseforge;
pub mod dep_project;
pub mod dep_resolve;
pub mod dep_select;
pub mod depgraph;
pub mod deps;
pub mod enrich;
pub mod fix_resolve;
pub mod forge_descriptor;
pub mod group_facts;
pub mod groups;
pub mod hangar;
pub mod hash_cache;
pub mod hash_probe;
pub mod holds;
pub mod install;
pub mod install_batch;
pub mod installed;
pub mod jar_scan_cache;
pub mod local;
pub mod manual_downloads;
pub mod mc_compat;
pub mod migration;
pub mod mod_annotation;
pub mod mod_lookup;
pub mod modpack;
pub mod modrinth;
pub mod optimise;
pub mod orphans;
pub mod pack_completion;
pub mod platform;
pub mod preflight;
pub mod project_cache;
pub mod range_describe;
pub(crate) mod registry_lock;
pub mod render;
pub mod same_mod;
pub mod store;
pub mod summary_cache;
pub mod trash;
pub mod txn;
pub mod unsupported;
pub mod update_check_store;
pub mod updates;
pub mod version_by_id_cache;
pub mod version_cache;
pub mod version_fix;
pub mod version_range;
pub mod version_support_matrix;
pub mod word_segment;

pub use platform::*;
