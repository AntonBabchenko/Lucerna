//! Java Runtime Environment downloader.

pub mod install;
pub mod layout;
pub mod manifest;
pub mod replace;
pub mod slots;
pub mod unavailable;

pub(crate) use install::marker_path;
pub use install::{
    ensure_jre, java_executable_path, JreOutcome, KeptJava, KeptReason, DEFAULT_LEGACY_COMPONENT,
};
pub(crate) use install::{ensure_jre_with, CHECK_BUDGET};
pub use slots::{lease, JreLease};
pub use unavailable::unavailable;
