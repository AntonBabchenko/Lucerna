//! Minecraft launch — argument construction, native extraction,
//! process spawn + lifecycle. Multi-instance: run state is keyed by instance id
//! in a shared `ProcessRegistry`.

pub mod argfile;
pub mod args;
pub mod classpath;
pub mod guardrail;
pub mod jvm_defaults;
pub mod natives;
pub mod options;
pub mod prepare;
pub mod quick_play;
pub mod spawn;
pub mod version_jar;

pub use options::LaunchOptions;
pub use quick_play::QuickPlay;
pub use spawn::{
    is_any_running, is_running, kill_all_running, running_snapshot, start, stop, ProcessExited,
    ProcessSpawned, SettingsSyncExitFailed, Started,
};
