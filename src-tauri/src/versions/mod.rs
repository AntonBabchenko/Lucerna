//! Version manifest + install pipeline.

pub mod assets;
pub mod check;
pub mod client;
pub mod install;
pub mod libraries;
pub mod loaders;
pub mod manifest;
pub(crate) mod refresh;
pub(crate) mod report;
pub mod resolve;
pub mod version_json;

pub use install::{install_version, InstallPhase, InstallProgress, JreFor, JrePhase};
pub use loaders::{Loader, LoaderVersion};
pub use manifest::{
    clear_cache_for_test as clear_manifest_cache_for_test, list_manifest, VersionEntry, VersionType,
};
pub use version_json::{parse as parse_version_json, VersionDetails};
