//! Imported themes: the `.json` format users share and where Lucerna keeps
//! the ones they added. A theme file is data only — hex colours and three
//! closed lists — so it can neither run nor fetch anything.
//!
//! Which token each public colour name paints is the frontend's business
//! (`src/lib/theme/tokens.ts`); the guide is `docs/THEMES.md`.

pub mod format;
pub mod store;
