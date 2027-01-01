//! Plan and settle a Minecraft-version-change mod migration.
//!
//! When a user changes an instance's MC version / loader, jars built for the
//! old platform stay in `mods/` and the game dies at pre-load. This module
//! PLANS remediation — deciding which installed mods can be re-fetched for
//! the instance's CURRENT platform — and separately maps the user's settled
//! decisions over that plan to the concrete steps applying it requires. It
//! never does the applying itself: no I/O beyond what's needed to unit-test
//! it lives here.
//!
//! [`build_migration_plan`], [`fold_new_dependencies`], and
//! [`resolve_migration_selections`] are pure: they take already-computed
//! [`PlatformVerdict`]s, already-fetched platform responses, or an
//! already-settled [`McMigrationSelections`], so they are unit-testable with
//! no I/O. The command layer (`commands::mods::mods_plan_mc_migration` for
//! planning, `commands::mods::mods_apply_mc_migration` for applying) does the
//! jar reads, network calls, and filesystem writes and feeds the results in.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::mods::compat::{
    classify, ClassifyFacts, IdentityKind, LiveAvailability, ModPlatformClass, UnjudgedReason,
};
use crate::mods::deps::ProjectKey;
use crate::mods::mc_compat::{PlatformAxis, PlatformVerdict};
use crate::mods::modpack::schema::ModpackVersionEntry;
use crate::mods::platform::{ModSource, ModVersion};

// =========================================================================
// Plan shape (crosses IPC)
// =========================================================================

/// An installed mod whose current jar already fits the instance's platform.
/// Nothing to do.
#[derive(Debug, Clone, Serialize, Type)]
pub struct FitsRow {
    pub sha1: String,
    pub name: String,
}

/// A `Violated` mod with a project to ask and a build the platform lists for
/// the instance's CURRENT MC + loader. `target` is what remediation would
/// install in place of `sha1`.
#[derive(Debug, Clone, Serialize, Type)]
pub struct ReplaceableRow {
    pub sha1: String,
    pub name: String,
    pub source: ModSource,
    pub project_id: String,
    pub target: ModVersion,
}

/// Why a `Violated` mod has no replacement plan. The UI shows different copy
/// for each — a failed query must never be read as "no build exists".
#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StrandedReason {
    /// The platform was asked for the instance's current MC + loader and
    /// returned no build.
    NoBuildForTarget,
    /// No project to ask — a hand-dropped jar with no platform identity.
    NoProjectToAsk,
    /// The pack owns this mod's versions; changing it piecemeal is the
    /// modpack version-switch flow, not this one.
    PackOrigin,
    /// The platform query itself failed (network, missing CurseForge key,
    /// project delisted / 404). Distinct from `NoBuildForTarget` on purpose.
    QueryFailed,
    /// The jar is violated on the LOADER-version axis (e.g. it needs Forge 52+
    /// but the instance runs an older Forge build), and the platform's build for
    /// this MC + loader-kind is the SAME jar already installed — so no reinstall
    /// can fix it. A Forge/NeoForge version is bumped every Minecraft version, so
    /// this is almost always the jar being built for a DIFFERENT Minecraft
    /// version than the instance runs (its loader is already the newest for its
    /// MC). The real remedy is changing the instance's Minecraft version, not
    /// "updating the loader" — surfaced as stranded (disable/remove/keep) with
    /// the version the jar declares it was built for, when known, so the UI can
    /// name it instead of promising a loader bump that does not exist.
    LoaderTooOld {
        /// The Minecraft version the jar's descriptor declares it targets
        /// (its `minecraft` dependency), verbatim, or `None` when it declares
        /// none. Purely for the message — never re-evaluated.
        built_for_mc: Option<String>,
    },
}

/// A `Violated` mod with no replacement plan. Carries WHY.
#[derive(Debug, Clone, Serialize, Type)]
pub struct StrandedRow {
    pub sha1: String,
    pub name: String,
    pub reason: StrandedReason,
}

/// The mod's page lists no build for the instance's platform, and the jar
/// itself makes no bounded statement. Probable, never proven — deliberately
/// NOT a `StrandedRow`: «needs your decision» is for what the loader WILL
/// reject.
#[derive(Debug, Clone, Serialize, Type)]
pub struct NoPlatformBuildRow {
    pub sha1: String,
    pub name: String,
}

/// A mod that could not be judged either way — named, with the true reason.
#[derive(Debug, Clone, Serialize, Type)]
pub struct UnjudgedRow {
    pub sha1: String,
    pub name: String,
    pub reason: UnjudgedReason,
}

/// A project a chosen target's required-dependency set needs, for which the
/// instance has NO installed jar at all today — fitting, violated, or
/// otherwise. A genuinely new addition the migration would pull in.
///
/// This is how the plan avoids the bug that motivated it: BiomesOPlenty
/// mandatorily requires `terrablender` and `glitchcore`. If a target the plan
/// wants to install needs a project the instance simply doesn't have a jar
/// for, that need must be visible here BEFORE the user accepts anything —
/// every jar an apply would touch must appear in the plan.
#[derive(Debug, Clone, Serialize, Type)]
pub struct NewDependencyRow {
    pub source: ModSource,
    pub project_id: String,
    pub target: ModVersion,
    /// Display names of the replaceable rows whose chosen target requires
    /// this project.
    pub needed_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Type, Default)]
pub struct McMigrationPlan {
    /// Nothing to do — the installed file already fits.
    pub fits: Vec<FitsRow>,
    /// Violated, a project to ask, and the platform lists a build for the
    /// instance's current MC + loader. Carries the target so the UI can name it.
    pub replaceable: Vec<ReplaceableRow>,
    /// Projects a chosen target's required-dependency set needs that the
    /// instance has no jar for at all today. See [`NewDependencyRow`].
    pub new_dependencies: Vec<NewDependencyRow>,
    /// Violated with no replacement: no build for the target, no project to
    /// query (hand-dropped), pack-origin, or the query itself failed. Each
    /// row carries WHY.
    pub stranded: Vec<StrandedRow>,
    /// See [`NoPlatformBuildRow`].
    pub no_platform_build: Vec<NoPlatformBuildRow>,
    /// Verdict was `Unknown` — surfaced in the summary, never folded into
    /// `fits`. A check that did not run must not read as a check that passed.
    pub unjudged: Vec<UnjudgedRow>,
    /// What the imported modpack is built for, next to what the instance runs.
    /// Filled by the command layer only when a pack-origin mod is stranded and
    /// the instance records which pack version it came from; see [`PackVerdict`].
    pub pack: Option<PackVerdict>,
}

/// Which part of planning is running — the dialog's loading label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MigrationPlanPhase {
    CheckingInstalled,
    FindingReplacements,
    ResolvingDependencies,
}

/// One progress tick of `mods_plan_mc_migration`. Every phase with work opens
/// with `done = 0`; a phase with nothing to do sends nothing.
#[derive(Debug, Clone, Serialize, Type)]
pub struct MigrationPlanProgress {
    pub phase: MigrationPlanPhase,
    pub done: u32,
    pub total: u32,
}

/// The pack-level half of the plan: whether the instance still runs the
/// platform its installed modpack version targets. The per-mod rows cannot say
/// this — a pack-owned mod is stranded, but the remedy is the pack's, not the
/// mod's.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PackVerdict {
    Known {
        pack_name: String,
        pack_version: String,
        /// The installed pack version's own entry — what a restore re-applies.
        current: ModpackVersionEntry,
        instance_mc: String,
        /// The instance's loader as the pack sources name it (`fabric`,
        /// `neoforge`, …).
        instance_loader: String,
        /// The instance runs a Minecraft version the installed pack version
        /// does not target.
        minecraft_differs: bool,
        /// The instance runs a loader the installed pack version does not
        /// target. Only ever true when the source lists loaders at all.
        loader_differs: bool,
        /// Other published versions of the pack an instance on this platform
        /// could switch to: they target `instance_mc`, and the instance's
        /// loader too wherever a version lists loaders.
        other_versions_for_instance: u32,
        /// Some version in the list names its loaders, so the count above did
        /// filter by loader for those — the UI names the loader with the count
        /// exactly when this is true, never a loader match it did not check.
        alternatives_by_loader: bool,
    },
    /// The version list could not be fetched, or does not contain the
    /// installed version. Never read as "matches" or as "differs".
    Unavailable { pack_name: String },
    /// A friend's set (`friend`): no catalogue has another version of it, only
    /// the friend's next file does.
    FromFriend,
}

/// Judge the instance's platform against the installed pack version. Pure.
///
/// `versions` is the pack's published version list, `None` when fetching it
/// failed. Minecraft decides first; a loader is compared only when the source
/// lists loaders at all (ATLauncher lists none), because an empty list cannot
/// contradict anything.
pub fn pack_verdict(
    versions: Option<&[ModpackVersionEntry]>,
    current_version_id: &str,
    pack_name: &str,
    pack_version: &str,
    instance_mc: &str,
    instance_loader_slug: &str,
) -> PackVerdict {
    let unavailable = || PackVerdict::Unavailable {
        pack_name: pack_name.to_string(),
    };
    let Some(versions) = versions else {
        return unavailable();
    };
    let Some(current) = versions.iter().find(|v| v.id == current_version_id) else {
        return unavailable();
    };
    let targets_instance_mc =
        |v: &ModpackVersionEntry| v.game_versions.iter().any(|g| g == instance_mc);
    // An empty loader list cannot contradict the instance's loader.
    let excludes_instance_loader = |v: &ModpackVersionEntry| {
        !v.loaders.is_empty()
            && !v
                .loaders
                .iter()
                .any(|l| l.eq_ignore_ascii_case(instance_loader_slug))
    };
    let other_versions = versions
        .iter()
        .filter(|v| {
            v.id != current_version_id && targets_instance_mc(v) && !excludes_instance_loader(v)
        })
        .count();
    PackVerdict::Known {
        pack_name: pack_name.to_string(),
        // The instance record names the installed version; when it does not,
        // the list entry says the same thing (a blank would read "Pack ").
        pack_version: if pack_version.is_empty() {
            current.version_number.clone()
        } else {
            pack_version.to_string()
        },
        current: current.clone(),
        instance_mc: instance_mc.to_string(),
        instance_loader: instance_loader_slug.to_string(),
        // Like the loader: an entry that names no Minecraft version cannot
        // contradict the instance's.
        minecraft_differs: !current.game_versions.is_empty() && !targets_instance_mc(current),
        loader_differs: excludes_instance_loader(current),
        // A pack's version list is a few hundred entries at most.
        other_versions_for_instance: u32::try_from(other_versions).unwrap_or(u32::MAX),
        alternatives_by_loader: versions.iter().any(|v| !v.loaders.is_empty()),
    }
}

// =========================================================================
// Pure bucketing
// =========================================================================

/// Why a mod has no [`replaceable_identity`](crate::mods::updates::replaceable_identity)
/// — the two reasons `replaceable_identity` collapses into one `None`, kept
/// distinct here so bucketing can pick the right [`StrandedReason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ineligible {
    PackOrigin,
    NoProject,
}

/// The platform's answer, for one project, to "what do you have for the
/// instance's current MC + loader". Already fetched by the command layer —
/// this module never does I/O.
#[derive(Debug, Clone)]
pub enum CandidateQuery {
    /// The platform answered (possibly with zero builds).
    Found(Vec<ModVersion>),
    /// The query itself failed.
    Failed,
}

/// One installed mod's already-computed verdict, identity, and (if
/// applicable) already-fetched candidate query. Feeds [`build_migration_plan`]
/// — every field here is data the caller already has in hand.
#[derive(Debug, Clone)]
pub struct ModMigrationInput {
    pub sha1: String,
    pub name: String,
    pub verdict: PlatformVerdict,
    /// `Ok` mirrors `replaceable_identity`'s `Some`; `Err` distinguishes WHY
    /// it was `None` (pack-origin vs no project at all).
    pub identity: Result<(ModSource, String), Ineligible>,
    /// `Some` when the command ran a REPLACEMENT query — `Violated` or
    /// family-rejected mods with an identity. The existence probe is
    /// `availability`.
    pub candidate: Option<CandidateQuery>,
    /// The Minecraft version the jar's descriptor declares it targets (its
    /// `minecraft` dependency range, verbatim), or `None`. Carried only so a
    /// loader-axis `LoaderTooOld` row can name what the jar was built for; never
    /// re-evaluated for bucketing.
    pub declared_mc: Option<String>,
    /// The jar's descriptor families do not include the instance's loader
    /// family (a Forge jar on a Fabric instance) — the same Connector-aware
    /// verdict `scan_instance` computes. The loader silently skips such a jar
    /// (spec D5: a Forge→Fabric switch left ten dead jars with every surface
    /// silent), so a family-mismatched mod is routed by THIS flag first,
    /// regardless of its platform-range verdict.
    pub family_mismatch: bool,
    /// The jar's descriptors could be read at all.
    pub readable: bool,
    /// `mc_compat::mc_fit_is_bounded` for this jar on this instance.
    pub mc_fit_bounded: bool,
    /// The existence probe's answer for THIS file (`compat::live_availability`).
    pub availability: LiveAvailability,
}

/// Bucket already-computed per-mod inputs into a plan. Pure — no I/O.
pub fn build_migration_plan(inputs: Vec<ModMigrationInput>) -> McMigrationPlan {
    let mut plan = McMigrationPlan::default();
    for input in inputs {
        // Spec D5: the loader-FAMILY axis routes FIRST. A foreign-family jar
        // typically reads platform-Fits (its foreign loader range is "not
        // applicable" here), yet the loader will silently skip the file — so
        // the platform verdict must not get the chance to file it under
        // "fits". Same shape as the Violated arm: a different-sha build for
        // the CURRENT loader is a replacement (перекачать под новый лоадер);
        // no build strands it; a hand-drop gets disable/remove via
        // NoProjectToAsk (this is also what gives audit #4's wrong-loader
        // hand-drops their actions instead of an unactionable `unjudged`).
        if input.family_mismatch {
            let reason = match input.identity {
                Err(Ineligible::PackOrigin) => Some(StrandedReason::PackOrigin),
                Err(Ineligible::NoProject) => Some(StrandedReason::NoProjectToAsk),
                Ok((source, project_id)) => match input.candidate {
                    Some(CandidateQuery::Found(versions)) => {
                        match versions.into_iter().next() {
                            // Same-file guard, as in the Violated arm: a
                            // reinstall of the byte-identical jar fixes nothing.
                            Some(target)
                                if target.primary_file.sha1.as_deref()
                                    == Some(input.sha1.as_str()) =>
                            {
                                Some(StrandedReason::NoBuildForTarget)
                            }
                            Some(target) => {
                                plan.replaceable.push(ReplaceableRow {
                                    sha1: input.sha1.clone(),
                                    name: input.name.clone(),
                                    source,
                                    project_id,
                                    target,
                                });
                                None
                            }
                            None => Some(StrandedReason::NoBuildForTarget),
                        }
                    }
                    Some(CandidateQuery::Failed) | None => Some(StrandedReason::QueryFailed),
                },
            };
            if let Some(reason) = reason {
                plan.stranded.push(StrandedRow {
                    sha1: input.sha1,
                    name: input.name,
                    reason,
                });
            }
            continue;
        }
        let identity = match &input.identity {
            Ok(_) => IdentityKind::Project,
            Err(Ineligible::PackOrigin) => IdentityKind::PackOwned,
            Err(Ineligible::NoProject) => IdentityKind::NoModPage,
        };
        let class = classify(&ClassifyFacts {
            readable: input.readable,
            rejected: false, // family-rejected jars were routed above
            verdict: &input.verdict,
            mc_fit_bounded: input.mc_fit_bounded,
            identity,
            availability: input.availability,
        });
        match class {
            ModPlatformClass::Fits => plan.fits.push(FitsRow {
                sha1: input.sha1,
                name: input.name,
            }),
            ModPlatformClass::NoPlatformBuild => plan.no_platform_build.push(NoPlatformBuildRow {
                sha1: input.sha1,
                name: input.name,
            }),
            // A check that did not run must not read as one that passed.
            ModPlatformClass::Unjudged(reason) => plan.unjudged.push(UnjudgedRow {
                sha1: input.sha1,
                name: input.name,
                reason,
            }),
            ModPlatformClass::Rejected => {
                // Unreachable: `rejected: false` above. Strand it rather than
                // drop the row — every mod must appear somewhere in the plan.
                plan.stranded.push(StrandedRow {
                    sha1: input.sha1,
                    name: input.name,
                    reason: StrandedReason::QueryFailed,
                });
            }
            ModPlatformClass::Violated => {
                let PlatformVerdict::Violated { axis, .. } = input.verdict else {
                    // Unreachable: `classify` returns `Violated` only for this variant.
                    continue;
                };
                let reason = match input.identity {
                    Err(Ineligible::PackOrigin) => Some(StrandedReason::PackOrigin),
                    Err(Ineligible::NoProject) => Some(StrandedReason::NoProjectToAsk),
                    Ok((source, project_id)) => match input.candidate {
                        Some(CandidateQuery::Found(versions)) => {
                            match versions.into_iter().next() {
                                // A candidate whose file is byte-identical to the
                                // installed jar is never a fix. The versions query
                                // filters by MC + loader-KIND only (blind to loader
                                // VERSION), so a loader-version violation gets back
                                // the same build already on disk; reinstalling it
                                // changes nothing and the post-apply rescan re-flags
                                // it — the "press Fix forever" loop. Strand it with a
                                // reason that names the real remedy rather than offer
                                // a no-op reinstall. Guarding on the file sha keeps
                                // the OTHER loader-axis direction (instance loader too
                                // new, a genuinely newer build exists) as a
                                // legitimate replacement.
                                Some(target)
                                    if target.primary_file.sha1.as_deref()
                                        == Some(input.sha1.as_str()) =>
                                {
                                    Some(match axis {
                                        PlatformAxis::Loader => StrandedReason::LoaderTooOld {
                                            built_for_mc: input.declared_mc.clone(),
                                        },
                                        PlatformAxis::Minecraft => StrandedReason::NoBuildForTarget,
                                    })
                                }
                                Some(target) => {
                                    plan.replaceable.push(ReplaceableRow {
                                        sha1: input.sha1.clone(),
                                        name: input.name.clone(),
                                        source,
                                        project_id,
                                        target,
                                    });
                                    None
                                }
                                None => Some(StrandedReason::NoBuildForTarget),
                            }
                        }
                        Some(CandidateQuery::Failed) => Some(StrandedReason::QueryFailed),
                        // Defensive: a violated, identified mod the command
                        // never queried. Every violated mod must still appear
                        // somewhere in the plan — treat an absent query the
                        // same as a failed one rather than silently drop the row.
                        None => Some(StrandedReason::QueryFailed),
                    },
                };
                if let Some(reason) = reason {
                    plan.stranded.push(StrandedRow {
                        sha1: input.sha1,
                        name: input.name,
                        reason,
                    });
                }
            }
        }
    }
    plan
}

// =========================================================================
// Replacement closure
// =========================================================================

/// One replaceable row's chosen target's required dependencies — already
/// resolved (I/O) by the command via `ModPlatform::resolve_deps`, exactly
/// once per target, the same call `mods_update_one` itself makes.
#[derive(Debug, Clone)]
pub struct TargetRequirement {
    pub row_name: String,
    pub required: Vec<ModVersion>,
}

/// Union every replaceable row's required-dependency list, dedupe by
/// project, and keep only the projects the instance has NO installed jar for
/// at all today — fitting, violated, or otherwise. A project that already has
/// an installed jar already has its own row elsewhere in the plan (`fits` /
/// `replaceable` / `stranded`); this surfaces only what is genuinely new.
/// Pure — no I/O.
pub fn fold_new_dependencies(
    requirements: &[TargetRequirement],
    already_installed: &HashSet<ProjectKey>,
) -> Vec<NewDependencyRow> {
    let mut out: Vec<NewDependencyRow> = Vec::new();
    for req in requirements {
        for dep in &req.required {
            let key = ProjectKey::of_version(dep);
            if already_installed.contains(&key) {
                continue;
            }
            match out
                .iter_mut()
                .find(|row| ProjectKey::of_version(&row.target) == key)
            {
                Some(existing) => {
                    if !existing.needed_by.contains(&req.row_name) {
                        existing.needed_by.push(req.row_name.clone());
                    }
                }
                None => out.push(NewDependencyRow {
                    source: dep.source,
                    project_id: dep.project_id.clone(),
                    target: dep.clone(),
                    needed_by: vec![req.row_name.clone()],
                }),
            }
        }
    }
    out
}

// =========================================================================
// Apply — settled user selections over an already-shown plan
// =========================================================================

/// Disposition the user chose for one [`StrandedRow`]. Deliberately carries
/// no `Default` impl — the jar behind a stranded row is PROVEN incompatible
/// (`Violated` verdict, no replacement plan), so there is no safe "the user
/// didn't say" fallback the way an un-selected `replaceable` row has (leaving
/// it installed is fine there — it is not proven broken by the plan itself,
/// only unconfirmed). Every [`StrandedSelection`] carries this as a mandatory
/// field (no `#[serde(default)]`), so an omitted `disposition` fails
/// deserialization at the IPC boundary rather than silently landing on
/// `Keep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum StrandedDisposition {
    Disable,
    Remove,
    Keep,
}

/// One `replaceable` row the user approved for replacement. Carries the
/// EXACT `target` [`McMigrationPlan::replaceable`] showed — see
/// [`McMigrationSelections`] for why apply never re-derives it.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ReplaceSelection {
    pub old_sha1: String,
    pub target: ModVersion,
}

/// One `stranded` row's chosen disposition.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct StrandedSelection {
    pub sha1: String,
    pub disposition: StrandedDisposition,
}

/// The user's full set of decisions over one [`McMigrationPlan`], submitted
/// to `mods_apply_mc_migration`.
///
/// Every field is self-contained: `replace` and `new_dependencies` carry the
/// full [`ModVersion`] target the plan already resolved, rather than a row
/// key the apply command would look back up. This is deliberate, not an
/// oversight:
///
/// - The plan already did the network work for these targets —
///   `ModPlatform::versions` per violated mod and `ModPlatform::resolve_deps`
///   per replaceable target, both in `mods_plan_mc_migration`. Re-deriving
///   that inside apply would repeat the work AND risk installing a build
///   different from the one the user actually reviewed (a newer version
///   could have been published in between) — breaking the very invariant
///   this module's doc comment states: "every jar an apply would touch must
///   appear in the plan before the user accepts anything".
/// - It structurally forecloses the bug this task exists to fix.
///   [`resolve_migration_selections`] never reads [`ModVersion::deps`] on any
///   target — there is no step where a target's OWN declared dependencies
///   (e.g. BiomesOPlenty mandatorily declaring `terrablender` +
///   `glitchcore`) could be consulted to silently add installs. Every
///   install this produces traces back to an explicit field the user (or
///   `mods_plan_mc_migration`'s prior run) already decided on.
///
/// Full array-level completeness for `stranded` (every row the plan showed
/// has a matching entry here) is intentionally NOT cross-checked against a
/// plan at apply time, for the same reason: telling a `stranded` row apart
/// from a `replaceable` one requires the platform query
/// `mods_plan_mc_migration` already ran, and re-running it here would be
/// exactly the "fresh resolution at apply time" this design avoids. What IS
/// enforced: [`StrandedDisposition`] has no default, so any row that DOES
/// appear in `stranded` carries an explicit choice — never a silently
/// defaulted one. Presenting one control per stranded row and requiring a
/// choice before enabling Apply is the UI's job.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct McMigrationSelections {
    /// `replaceable` rows approved for replacement. A row NOT listed here is
    /// left exactly as-is — its old, incompatible jar stays installed. That
    /// is a legitimate choice ("fix this one later"), unlike a stranded
    /// row's disposition, which has no safe default.
    pub replace: Vec<ReplaceSelection>,
    /// `new_dependencies` rows approved for install alongside whichever
    /// replacement(s) need them.
    pub new_dependencies: Vec<ModVersion>,
    /// One entry per `stranded` row the user decided on.
    pub stranded: Vec<StrandedSelection>,
}

/// One concrete step [`resolve_migration_selections`] derives from a settled
/// [`McMigrationSelections`]. The apply command executes these one at a
/// time — never as one atomic batch — so a single row's failure never
/// withdraws a sibling row's already-applied change.
#[derive(Debug, Clone, PartialEq)]
pub enum MigrationAction {
    /// Remove `old_sha1`'s jar and install `target` in its place. No
    /// dependency resolution: the plan already resolved and pruned what this
    /// replacement needs; anything more is a `new_dependencies` row the user
    /// separately accepted (or didn't).
    Replace {
        old_sha1: String,
        target: ModVersion,
    },
    /// Install a genuinely new jar for a project the instance has none of
    /// today (an accepted `new_dependencies` row).
    InstallNewDependency { target: ModVersion },
    /// Disable a stranded mod's jar in place (`.jar` → `.jar.disabled`).
    DisableStranded { sha1: String },
    /// Remove a stranded mod's jar and registry record outright.
    RemoveStranded { sha1: String },
    // `Keep` produces no action — see `resolve_migration_selections`.
}

/// Map a settled [`McMigrationSelections`] to the concrete steps the apply
/// command must execute. Pure — no I/O, no dependency resolution — so it is
/// unit-testable without an `AppHandle` or network.
///
/// Deliberately never reads `target.deps` on any [`ModVersion`] passed in:
/// expanding a target's own declared dependencies into extra installs here
/// would silently reintroduce the exact bug this module exists to fix (see
/// `replace_never_pulls_in_a_kept_dependency_from_target_deps` below). Every
/// action this schedules comes from a field the caller already decided on —
/// `replace` and `new_dependencies` — never inferred from a target's own
/// metadata.
pub fn resolve_migration_selections(selections: &McMigrationSelections) -> Vec<MigrationAction> {
    let mut actions = Vec::with_capacity(
        selections.replace.len() + selections.new_dependencies.len() + selections.stranded.len(),
    );
    for r in &selections.replace {
        actions.push(MigrationAction::Replace {
            old_sha1: r.old_sha1.clone(),
            target: r.target.clone(),
        });
    }
    for dep in &selections.new_dependencies {
        actions.push(MigrationAction::InstallNewDependency {
            target: dep.clone(),
        });
    }
    for s in &selections.stranded {
        match s.disposition {
            StrandedDisposition::Disable => actions.push(MigrationAction::DisableStranded {
                sha1: s.sha1.clone(),
            }),
            StrandedDisposition::Remove => actions.push(MigrationAction::RemoveStranded {
                sha1: s.sha1.clone(),
            }),
            // Explicit no-op: `Keep` means "leave the jar exactly as it is".
            // No `_ =>` wildcard above — a future disposition variant must be
            // handled here explicitly, not silently fall through to a no-op.
            StrandedDisposition::Keep => {}
        }
    }
    actions
}

// =========================================================================
// Apply report
// =========================================================================

/// What happened when one [`MigrationAction`] was executed.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McMigrationRowOutcome {
    Replaced {
        old_sha1: String,
        name: String,
        new_sha1: String,
    },
    InstalledDependency {
        name: String,
        sha1: String,
    },
    Disabled {
        sha1: String,
        name: String,
    },
    Removed {
        sha1: String,
        name: String,
    },
    /// The action failed. Every OTHER row's outcome in the same report is
    /// unaffected — apply never withdraws a sibling row's already-applied
    /// change because one row failed.
    Failed {
        name: String,
        error: crate::error::Error,
    },
}

/// Full result of one `mods_apply_mc_migration` call: what happened to every
/// action the settled selection produced, success and failure both.
#[derive(Debug, Clone, Serialize, Type, Default)]
pub struct McMigrationReport {
    pub outcomes: Vec<McMigrationRowOutcome>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::mc_compat::PlatformAxis;
    use crate::mods::platform::{LoaderKind, ModFile};

    // ── the pack-level verdict ─────────────────────────────────────────────
    fn pack_entry(id: &str, mc: &[&str], loaders: &[&str]) -> ModpackVersionEntry {
        ModpackVersionEntry {
            id: id.into(),
            name: id.into(),
            version_number: id.into(),
            game_versions: mc.iter().map(|s| (*s).into()).collect(),
            loaders: loaders.iter().map(|s| (*s).into()).collect(),
            date_published: "2026-08-02T00:00:00Z".into(),
        }
    }

    fn verdict_for(
        versions: Option<&[ModpackVersionEntry]>,
        instance_mc: &str,
        loader: &str,
    ) -> PackVerdict {
        pack_verdict(
            versions,
            "cur",
            "Fabulously Optimized",
            "14.0.0-beta.4",
            instance_mc,
            loader,
        )
    }

    #[test]
    fn an_entry_naming_no_minecraft_version_does_not_contradict_the_instance() {
        // A source that tags no game version: missing data, not a mismatch.
        let list = [pack_entry("cur", &[], &["fabric"])];
        match verdict_for(Some(&list), "26.1.1", "fabric") {
            PackVerdict::Known {
                minecraft_differs,
                loader_differs,
                ..
            } => {
                assert!(!minecraft_differs);
                assert!(!loader_differs);
            }
            other => panic!("expected Known, got {other:?}"),
        }
    }

    #[test]
    fn an_unrecorded_pack_version_is_named_from_the_list() {
        let list = [pack_entry("cur", &["26.2"], &["fabric"])];
        match pack_verdict(
            Some(&list),
            "cur",
            "Fabulously Optimized",
            "",
            "26.1.1",
            "fabric",
        ) {
            PackVerdict::Known { pack_version, .. } => assert_eq!(pack_version, "cur"),
            other => panic!("expected Known, got {other:?}"),
        }
    }

    #[test]
    fn a_failed_version_request_is_unavailable_never_a_platform_claim() {
        assert!(matches!(
            verdict_for(None, "26.1.1", "fabric"),
            PackVerdict::Unavailable { .. }
        ));
    }

    #[test]
    fn an_installed_version_missing_from_the_list_is_unavailable() {
        let list = [pack_entry("other", &["26.2"], &["fabric"])];
        assert!(matches!(
            verdict_for(Some(&list), "26.1.1", "fabric"),
            PackVerdict::Unavailable { .. }
        ));
    }

    #[test]
    fn a_minecraft_version_outside_the_packs_is_a_platform_difference() {
        // Fabulously Optimized 14.0.0-beta.4 targets 26.2; the instance was
        // re-versioned to 26.1.1 with the pack left attached.
        let list = [pack_entry("cur", &["26.2"], &["fabric"])];
        match verdict_for(Some(&list), "26.1.1", "fabric") {
            PackVerdict::Known {
                minecraft_differs,
                loader_differs,
                current,
                instance_mc,
                instance_loader,
                pack_name,
                pack_version,
                ..
            } => {
                assert!(minecraft_differs);
                assert!(!loader_differs);
                assert_eq!(instance_loader, "fabric");
                assert_eq!(current.id, "cur");
                assert_eq!(instance_mc, "26.1.1");
                assert_eq!(pack_name, "Fabulously Optimized");
                assert_eq!(pack_version, "14.0.0-beta.4");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_listed_loader_that_differs_is_a_loader_difference_only() {
        // The Minecraft version still matches — the UI must not call this a
        // Minecraft mismatch.
        let list = [pack_entry("cur", &["1.21.1"], &["neoforge"])];
        assert!(matches!(
            verdict_for(Some(&list), "1.21.1", "fabric"),
            PackVerdict::Known {
                minecraft_differs: false,
                loader_differs: true,
                ..
            }
        ));
    }

    #[test]
    fn an_unlisted_loader_cannot_contradict_a_matching_minecraft() {
        // ATLauncher lists no loaders at all.
        let list = [pack_entry("cur", &["1.21.1"], &[])];
        assert!(matches!(
            verdict_for(Some(&list), "1.21.1", "neoforge"),
            PackVerdict::Known {
                minecraft_differs: false,
                loader_differs: false,
                ..
            }
        ));
    }

    #[test]
    fn loader_comparison_ignores_case() {
        let list = [pack_entry("cur", &["1.21.1"], &["NeoForge"])];
        assert!(matches!(
            verdict_for(Some(&list), "1.21.1", "neoforge"),
            PackVerdict::Known {
                loader_differs: false,
                ..
            }
        ));
    }

    #[test]
    fn other_versions_count_only_versions_for_the_instances_loader_too() {
        // An instance moved from NeoForge to Fabric: another NeoForge build of
        // the pack for the same Minecraft is no alternative. A source that
        // lists no loaders cannot rule a version out.
        let list = [
            pack_entry("cur", &["1.21.1"], &["neoforge"]),
            pack_entry("neo", &["1.21.1"], &["neoforge"]),
            pack_entry("fab", &["1.21.1"], &["Fabric"]),
            pack_entry("unlisted", &["1.21.1"], &[]),
        ];
        assert!(matches!(
            verdict_for(Some(&list), "1.21.1", "fabric"),
            PackVerdict::Known {
                other_versions_for_instance: 2,
                ..
            }
        ));
    }

    #[test]
    fn alternatives_are_by_loader_as_soon_as_any_version_lists_one() {
        // CurseForge: an untagged installed file next to loader-tagged ones —
        // the count did filter by loader, so the UI must say so.
        let mixed = [
            pack_entry("cur", &["1.20.1"], &[]),
            pack_entry("neo", &["1.20.1"], &["neoforge"]),
        ];
        assert!(matches!(
            verdict_for(Some(&mixed), "1.20.1", "forge"),
            PackVerdict::Known {
                alternatives_by_loader: true,
                other_versions_for_instance: 0,
                ..
            }
        ));
        let untagged = [
            pack_entry("cur", &["1.20.1"], &[]),
            pack_entry("old", &["1.20.1"], &[]),
        ];
        assert!(matches!(
            verdict_for(Some(&untagged), "1.20.1", "forge"),
            PackVerdict::Known {
                alternatives_by_loader: false,
                other_versions_for_instance: 1,
                ..
            }
        ));
    }

    #[test]
    fn other_versions_count_only_other_ids_for_the_instances_minecraft() {
        let list = [
            pack_entry("cur", &["26.2"], &["fabric"]),
            pack_entry("a", &["26.1.1"], &["fabric"]),
            pack_entry("b", &["26.1.1", "26.1.2"], &["fabric"]),
            pack_entry("c", &["26.1.2"], &["fabric"]),
        ];
        assert!(matches!(
            verdict_for(Some(&list), "26.1.1", "fabric"),
            PackVerdict::Known {
                other_versions_for_instance: 2,
                ..
            }
        ));
    }

    fn version(source: ModSource, project_id: &str, version_id: &str) -> ModVersion {
        ModVersion {
            source,
            project_id: project_id.into(),
            version_id: version_id.into(),
            name: format!("{project_id}-name"),
            version_number: version_id.into(),
            mc_versions: vec!["1.20.1".into()],
            loaders: vec![LoaderKind::Forge],
            primary_file: ModFile {
                filename: format!("{project_id}-{version_id}.jar"),
                url: "https://example/mod.jar".into(),
                sha1: Some("aa".into()),
                size: 1.0,
                distribution_allowed: true,
                sha256: None,
            },
            deps: vec![],
            published_at: None,
        }
    }

    fn version_with_sha(
        source: ModSource,
        project_id: &str,
        version_id: &str,
        sha: &str,
    ) -> ModVersion {
        let mut v = version(source, project_id, version_id);
        v.primary_file.sha1 = Some(sha.into());
        v
    }

    fn violated() -> PlatformVerdict {
        PlatformVerdict::Violated {
            axis: PlatformAxis::Minecraft,
            declared: "[1.21,1.22)".into(),
            actual: "1.20.1".into(),
            source: crate::mods::local::DescriptorSource::ModsToml,
            family: crate::mods::version_range::RangeFamily::Maven,
        }
    }

    fn violated_loader() -> PlatformVerdict {
        PlatformVerdict::Violated {
            axis: PlatformAxis::Loader,
            declared: "[52,)".into(),
            actual: "47".into(),
            source: crate::mods::local::DescriptorSource::ModsToml,
            family: crate::mods::version_range::RangeFamily::Maven,
        }
    }

    fn input(
        sha1: &str,
        name: &str,
        verdict: PlatformVerdict,
        identity: Result<(ModSource, String), Ineligible>,
        candidate: Option<CandidateQuery>,
    ) -> ModMigrationInput {
        ModMigrationInput {
            sha1: sha1.into(),
            name: name.into(),
            verdict,
            identity,
            candidate,
            declared_mc: None,
            family_mismatch: false,
            readable: true,
            mc_fit_bounded: false,
            availability: LiveAvailability::NotAsked,
        }
    }

    /// A Fits/Unknown mod as the existence probe left it. The sha IS the name,
    /// so a multi-row fixture stays readable.
    fn probed(
        name: &str,
        verdict: PlatformVerdict,
        availability: LiveAvailability,
        mc_fit_bounded: bool,
    ) -> ModMigrationInput {
        ModMigrationInput {
            availability,
            mc_fit_bounded,
            ..input(
                name,
                name,
                verdict,
                Ok((ModSource::Modrinth, "p".to_string())),
                None,
            )
        }
    }

    fn family_input(
        sha1: &str,
        name: &str,
        identity: Result<(ModSource, String), Ineligible>,
        candidate: Option<CandidateQuery>,
    ) -> ModMigrationInput {
        // A family-mismatched jar typically reads platform-Fits (its foreign
        // loader range is "not applicable" on this instance) — which is
        // exactly why bucketing must consult the family flag FIRST.
        ModMigrationInput {
            family_mismatch: true,
            ..input(sha1, name, PlatformVerdict::Fits, identity, candidate)
        }
    }

    // -- spec D5: the loader-family axis joins the plan ---------------------

    #[test]
    fn family_mismatch_with_a_build_for_the_current_loader_is_replaceable() {
        let target = version_with_sha(ModSource::Modrinth, "jei", "fabric-build", "bb");
        let plan = build_migration_plan(vec![family_input(
            "aa",
            "JEI (forge jar on fabric)",
            Ok((ModSource::Modrinth, "jei".to_string())),
            Some(CandidateQuery::Found(vec![target.clone()])),
        )]);
        assert!(
            plan.fits.is_empty(),
            "a dead foreign-family jar must never read as fit"
        );
        assert_eq!(plan.replaceable.len(), 1);
        assert_eq!(plan.replaceable[0].target, target);
    }

    #[test]
    fn family_mismatch_with_no_build_is_stranded_no_build() {
        let plan = build_migration_plan(vec![family_input(
            "aa",
            "Forge-only mod",
            Ok((ModSource::Modrinth, "fo".to_string())),
            Some(CandidateQuery::Found(vec![])),
        )]);
        assert_eq!(plan.stranded.len(), 1);
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::NoBuildForTarget
        ));
    }

    #[test]
    fn family_mismatch_with_failed_query_is_stranded_query_failed() {
        let plan = build_migration_plan(vec![family_input(
            "aa",
            "Rate Limited",
            Ok((ModSource::Modrinth, "rl".to_string())),
            Some(CandidateQuery::Failed),
        )]);
        assert_eq!(plan.stranded.len(), 1);
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::QueryFailed
        ));
    }

    #[test]
    fn family_mismatch_hand_drop_is_stranded_with_actions_not_unjudged() {
        // Audit #4: the wrong-loader hand-drop used to land in `unjudged`
        // («переносить нечего» while the chip counted it). Stranded rows carry
        // disable/remove/keep — the actions such a jar actually needs.
        let plan = build_migration_plan(vec![family_input(
            "aa",
            "sodium-fabric.jar on forge",
            Err(Ineligible::NoProject),
            None,
        )]);
        assert!(plan.unjudged.is_empty());
        assert_eq!(plan.stranded.len(), 1);
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::NoProjectToAsk
        ));
    }

    #[test]
    fn family_mismatch_same_file_candidate_is_stranded_not_a_noop_reinstall() {
        let target = version_with_sha(ModSource::Modrinth, "x", "same", "aa");
        let plan = build_migration_plan(vec![family_input(
            "aa",
            "Same file",
            Ok((ModSource::Modrinth, "x".to_string())),
            Some(CandidateQuery::Found(vec![target])),
        )]);
        assert!(plan.replaceable.is_empty());
        assert_eq!(plan.stranded.len(), 1);
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::NoBuildForTarget
        ));
    }

    // -- build_migration_plan ---------------------------------------------

    #[test]
    fn fits_mod_lands_in_fits() {
        let plan = build_migration_plan(vec![input(
            "s1",
            "Fine Mod",
            PlatformVerdict::Fits,
            Err(Ineligible::NoProject),
            None,
        )]);
        assert_eq!(plan.fits.len(), 1);
        assert_eq!(plan.fits[0].sha1, "s1");
        assert!(plan.replaceable.is_empty());
        assert!(plan.stranded.is_empty());
        assert!(plan.unjudged.is_empty());
    }

    // -- 2026-09-20 spec: the existence probe is weighed, not obeyed --

    #[test]
    fn fits_with_no_published_build_and_an_open_range_is_a_no_build_row() {
        // Jade 1.20.1 on MC 1.21 — the 7↔3 true positive. Still flagged, but
        // never as «needs your decision»: nothing here is proven.
        let plan = build_migration_plan(vec![probed(
            "Jade",
            PlatformVerdict::Fits,
            LiveAvailability::NoBuilds,
            false,
        )]);
        assert!(plan.fits.is_empty(), "no-build mod must not read as fit");
        assert!(
            plan.stranded.is_empty(),
            "and must not read as proven broken"
        );
        assert_eq!(plan.no_platform_build.len(), 1);
    }

    #[test]
    fn fits_with_no_published_build_and_a_bounded_range_stays_fits() {
        // Eating Animations: `[1.21.0,1.22)` on 1.21.1, page tagged `1.21` only.
        let plan = build_migration_plan(vec![probed(
            "Eating Animations",
            PlatformVerdict::Fits,
            LiveAvailability::NoBuilds,
            true,
        )]);
        assert_eq!(plan.fits.len(), 1);
        assert!(plan.no_platform_build.is_empty());
    }

    #[test]
    fn fits_with_published_builds_stays_fits() {
        let plan = build_migration_plan(vec![probed(
            "Cloth Config",
            PlatformVerdict::Fits,
            LiveAvailability::OtherBuildsOnly,
            false,
        )]);
        assert_eq!(plan.fits.len(), 1);
    }

    #[test]
    fn fits_with_failed_probe_stays_fits() {
        // A flaky probe never relabels a fit mod.
        let plan = build_migration_plan(vec![probed(
            "Rate Limited Fit Mod",
            PlatformVerdict::Fits,
            LiveAvailability::Unreachable,
            false,
        )]);
        assert_eq!(plan.fits.len(), 1);
        assert!(plan.no_platform_build.is_empty());
    }

    #[test]
    fn unknown_with_no_published_build_is_a_no_build_row() {
        let plan = build_migration_plan(vec![probed(
            "Undeclared No-Build Mod",
            PlatformVerdict::Unknown,
            LiveAvailability::NoBuilds,
            false,
        )]);
        assert!(
            plan.unjudged.is_empty(),
            "a definitive no-build answer IS a judgement"
        );
        assert!(plan.stranded.is_empty());
        assert_eq!(plan.no_platform_build.len(), 1);
    }

    #[test]
    fn unknown_whose_file_the_platform_lists_fits() {
        // Kiwi, YACL, Sinytra Connector `-full`, Kotlin for Forge `-all`: no
        // declared range, and Modrinth lists this exact file for this platform.
        let plan = build_migration_plan(vec![probed(
            "Kiwi",
            PlatformVerdict::Unknown,
            LiveAvailability::FileListed,
            false,
        )]);
        assert_eq!(plan.fits.len(), 1);
        assert!(plan.unjudged.is_empty());
    }

    #[test]
    fn unknown_with_other_builds_only_is_unjudged_by_name() {
        // Builds existing does not judge the FILE — never fits, and now named.
        let plan = build_migration_plan(vec![probed(
            "Undeclared Mod With Builds",
            PlatformVerdict::Unknown,
            LiveAvailability::OtherBuildsOnly,
            false,
        )]);
        assert!(plan.fits.is_empty());
        assert_eq!(plan.unjudged.len(), 1);
        assert_eq!(plan.unjudged[0].name, "Undeclared Mod With Builds");
        assert_eq!(plan.unjudged[0].reason, UnjudgedReason::FileNotListed);
    }

    #[test]
    fn the_chip_and_the_plan_are_two_projections_of_one_class() {
        use crate::mods::compat::{compat_status, ModCompatStatus};
        let target = version(ModSource::Modrinth, "bop", "v2");
        let inputs = vec![
            probed(
                "fit",
                PlatformVerdict::Fits,
                LiveAvailability::OtherBuildsOnly,
                false,
            ),
            probed(
                "bounded",
                PlatformVerdict::Fits,
                LiveAvailability::NoBuilds,
                true,
            ),
            probed(
                "no-build",
                PlatformVerdict::Fits,
                LiveAvailability::NoBuilds,
                false,
            ),
            probed(
                "listed",
                PlatformVerdict::Unknown,
                LiveAvailability::FileListed,
                false,
            ),
            probed(
                "unlisted",
                PlatformVerdict::Unknown,
                LiveAvailability::OtherBuildsOnly,
                false,
            ),
            input(
                "viol",
                "viol",
                violated(),
                Ok((ModSource::Modrinth, "bop".to_string())),
                Some(CandidateQuery::Found(vec![target])),
            ),
            family_input("fam", "fam", Err(Ineligible::NoProject), None),
        ];

        // What the chip would flag: offline (rejected / violated) ∪ live `Incompatible`.
        let mut chip: Vec<String> = inputs
            .iter()
            .filter(|i| {
                let identity = match &i.identity {
                    Ok(_) => IdentityKind::Project,
                    Err(Ineligible::PackOrigin) => IdentityKind::PackOwned,
                    Err(Ineligible::NoProject) => IdentityKind::NoModPage,
                };
                let class = classify(&ClassifyFacts {
                    readable: i.readable,
                    rejected: i.family_mismatch,
                    verdict: &i.verdict,
                    mc_fit_bounded: i.mc_fit_bounded,
                    identity,
                    availability: i.availability,
                });
                matches!(
                    class,
                    ModPlatformClass::Rejected | ModPlatformClass::Violated
                ) || compat_status(class, None) == ModCompatStatus::Incompatible
            })
            .map(|i| i.sha1.clone())
            .collect();

        let plan = build_migration_plan(inputs);
        let mut actionable: Vec<String> = plan
            .replaceable
            .iter()
            .map(|r| r.sha1.clone())
            .chain(plan.stranded.iter().map(|r| r.sha1.clone()))
            .chain(plan.no_platform_build.iter().map(|r| r.sha1.clone()))
            .collect();
        chip.sort();
        actionable.sort();
        assert_eq!(chip, actionable);
        assert_eq!(chip, vec!["fam", "no-build", "viol"]);
    }

    #[test]
    fn violated_with_identity_and_a_found_build_is_replaceable() {
        let target = version(ModSource::Modrinth, "bop", "v-1201");
        let plan = build_migration_plan(vec![input(
            "s1",
            "Biomes O' Plenty",
            violated(),
            Ok((ModSource::Modrinth, "bop".to_string())),
            Some(CandidateQuery::Found(vec![target.clone()])),
        )]);
        assert!(plan.fits.is_empty());
        assert_eq!(plan.replaceable.len(), 1);
        let row = &plan.replaceable[0];
        assert_eq!(row.sha1, "s1");
        assert_eq!(row.project_id, "bop");
        assert_eq!(row.target, target);
        assert!(plan.stranded.is_empty());
    }

    #[test]
    fn violated_with_no_build_for_target_is_stranded() {
        let plan = build_migration_plan(vec![input(
            "s1",
            "Old Mod",
            violated(),
            Ok((ModSource::Modrinth, "old".to_string())),
            Some(CandidateQuery::Found(vec![])),
        )]);
        assert!(plan.replaceable.is_empty());
        assert_eq!(plan.stranded.len(), 1);
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::NoBuildForTarget
        ));
    }

    #[test]
    fn loader_axis_violation_whose_only_build_is_the_installed_jar_is_stranded_not_replaceable() {
        // Xaero's Minimap: declares forge >= 52, instance runs an older Forge.
        // The MC + loader-KIND query returns the same build already installed
        // (file sha "aa"), so a reinstall is a no-op that the post-apply rescan
        // re-flags — the reported "press Fix forever" loop. Must be stranded
        // (LoaderTooOld), never replaceable.
        let target = version_with_sha(ModSource::Modrinth, "xaero", "26.4.2", "aa");
        let plan = build_migration_plan(vec![ModMigrationInput {
            sha1: "aa".into(), // installed jar sha == the candidate's file sha
            name: "Xaero's Minimap".into(),
            verdict: violated_loader(),
            identity: Ok((ModSource::Modrinth, "xaero".to_string())),
            candidate: Some(CandidateQuery::Found(vec![target])),
            declared_mc: Some("1.21.1".into()),
            family_mismatch: false,
            readable: true,
            mc_fit_bounded: false,
            availability: LiveAvailability::NotAsked,
        }]);
        assert!(
            plan.replaceable.is_empty(),
            "a same-file reinstall must never be offered as replaceable"
        );
        assert_eq!(plan.stranded.len(), 1);
        // Stranded as LoaderTooOld, carrying the version the jar was built for so
        // the UI can say "built for 1.21.1" instead of promising a loader bump.
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::LoaderTooOld {
                built_for_mc: Some(ref mc)
            } if mc == "1.21.1"
        ));
    }

    #[test]
    fn loader_axis_violation_with_a_genuinely_different_build_stays_replaceable() {
        // The other loader-axis direction: the instance loader is fine for a
        // NEWER mod build that differs from what's installed (sha "bb" != "aa").
        // That IS fixable by replacement, so it must stay replaceable — the
        // same-file guard must not strand a real update.
        let target = version_with_sha(ModSource::Modrinth, "mymod", "2.0", "bb");
        let plan = build_migration_plan(vec![input(
            "aa",
            "My Mod",
            violated_loader(),
            Ok((ModSource::Modrinth, "mymod".to_string())),
            Some(CandidateQuery::Found(vec![target.clone()])),
        )]);
        assert_eq!(plan.replaceable.len(), 1);
        assert_eq!(plan.replaceable[0].target, target);
        assert!(plan.stranded.is_empty());
    }

    #[test]
    fn violated_with_no_project_to_ask_is_stranded() {
        let plan = build_migration_plan(vec![input(
            "s1",
            "Dropped In Jar",
            violated(),
            Err(Ineligible::NoProject),
            None,
        )]);
        assert_eq!(plan.stranded.len(), 1);
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::NoProjectToAsk
        ));
    }

    #[test]
    fn violated_pack_origin_mod_is_stranded() {
        let plan = build_migration_plan(vec![input(
            "s1",
            "Bundled Mod",
            violated(),
            Err(Ineligible::PackOrigin),
            None,
        )]);
        assert_eq!(plan.stranded.len(), 1);
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::PackOrigin
        ));
    }

    #[test]
    fn violated_with_a_failed_query_is_stranded_and_distinct_from_no_build() {
        let plan = build_migration_plan(vec![input(
            "s1",
            "Rate Limited Mod",
            violated(),
            Ok((ModSource::Modrinth, "rl".to_string())),
            Some(CandidateQuery::Failed),
        )]);
        assert_eq!(plan.stranded.len(), 1);
        // Load-bearing: a failed query must never be read as proof no
        // build exists.
        assert!(matches!(
            plan.stranded[0].reason,
            StrandedReason::QueryFailed
        ));
        assert!(!matches!(
            plan.stranded[0].reason,
            StrandedReason::NoBuildForTarget
        ));
    }

    #[test]
    fn unknown_verdict_lands_in_unjudged_not_fits() {
        let plan = build_migration_plan(vec![input(
            "s1",
            "Undeclared Mod",
            PlatformVerdict::Unknown,
            Ok((ModSource::Modrinth, "u".to_string())),
            None,
        )]);
        assert_eq!(plan.unjudged.len(), 1);
        // a known project that was never asked
        assert_eq!(plan.unjudged[0].reason, UnjudgedReason::NoLoader);
        assert!(plan.fits.is_empty());
        assert!(plan.replaceable.is_empty());
        assert!(plan.stranded.is_empty());
    }

    #[test]
    fn mixed_batch_buckets_each_mod_independently() {
        let target = version(ModSource::Modrinth, "bop", "v2");
        let inputs = vec![
            input(
                "f1",
                "Fits",
                PlatformVerdict::Fits,
                Err(Ineligible::NoProject),
                None,
            ),
            input(
                "r1",
                "Replaceable",
                violated(),
                Ok((ModSource::Modrinth, "bop".to_string())),
                Some(CandidateQuery::Found(vec![target])),
            ),
            input(
                "u1",
                "Unjudged",
                PlatformVerdict::Unknown,
                Err(Ineligible::NoProject),
                None,
            ),
            input(
                "s1",
                "Stranded",
                violated(),
                Err(Ineligible::NoProject),
                None,
            ),
        ];
        let plan = build_migration_plan(inputs);
        assert_eq!(plan.fits.len(), 1);
        assert_eq!(plan.replaceable.len(), 1);
        assert_eq!(plan.stranded.len(), 1);
        assert_eq!(plan.unjudged.len(), 1);
    }

    // -- fold_new_dependencies ---------------------------------------------

    #[test]
    fn required_project_already_installed_is_not_a_new_dependency() {
        let terrablender = version(ModSource::Modrinth, "terrablender", "t2");
        let requirements = vec![TargetRequirement {
            row_name: "Biomes O' Plenty".into(),
            required: vec![terrablender.clone()],
        }];
        let mut already: HashSet<ProjectKey> = HashSet::new();
        already.insert(ProjectKey::of_version(&terrablender));
        assert!(fold_new_dependencies(&requirements, &already).is_empty());
    }

    #[test]
    fn required_project_not_installed_anywhere_is_a_new_dependency() {
        let glitchcore = version(ModSource::Modrinth, "glitchcore", "g2");
        let requirements = vec![TargetRequirement {
            row_name: "Biomes O' Plenty".into(),
            required: vec![glitchcore.clone()],
        }];
        let out = fold_new_dependencies(&requirements, &HashSet::new());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].project_id, "glitchcore");
        assert_eq!(out[0].target, glitchcore);
        assert_eq!(out[0].needed_by, vec!["Biomes O' Plenty".to_string()]);
    }

    #[test]
    fn same_new_dependency_needed_by_two_targets_is_deduped_with_both_names() {
        let glitchcore = version(ModSource::Modrinth, "glitchcore", "g2");
        let requirements = vec![
            TargetRequirement {
                row_name: "Biomes O' Plenty".into(),
                required: vec![glitchcore.clone()],
            },
            TargetRequirement {
                row_name: "Terrablender".into(),
                required: vec![glitchcore.clone()],
            },
        ];
        let out = fold_new_dependencies(&requirements, &HashSet::new());
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].needed_by,
            vec!["Biomes O' Plenty".to_string(), "Terrablender".to_string()]
        );
    }

    #[test]
    fn no_requirements_yields_no_new_dependencies() {
        assert!(fold_new_dependencies(&[], &HashSet::new()).is_empty());
    }

    // -- resolve_migration_selections ---------------------------------------

    #[test]
    fn stranded_keep_disposition_produces_no_action() {
        let selections = McMigrationSelections {
            replace: vec![],
            new_dependencies: vec![],
            stranded: vec![StrandedSelection {
                sha1: "s1".into(),
                disposition: StrandedDisposition::Keep,
            }],
        };
        assert!(resolve_migration_selections(&selections).is_empty());
    }

    #[test]
    fn stranded_disable_and_remove_dispositions_map_to_their_actions() {
        let selections = McMigrationSelections {
            replace: vec![],
            new_dependencies: vec![],
            stranded: vec![
                StrandedSelection {
                    sha1: "disable-me".into(),
                    disposition: StrandedDisposition::Disable,
                },
                StrandedSelection {
                    sha1: "remove-me".into(),
                    disposition: StrandedDisposition::Remove,
                },
                StrandedSelection {
                    sha1: "keep-me".into(),
                    disposition: StrandedDisposition::Keep,
                },
            ],
        };
        let actions = resolve_migration_selections(&selections);
        assert_eq!(actions.len(), 2, "Keep must not produce a third action");
        assert!(actions.contains(&MigrationAction::DisableStranded {
            sha1: "disable-me".into()
        }));
        assert!(actions.contains(&MigrationAction::RemoveStranded {
            sha1: "remove-me".into()
        }));
    }

    #[test]
    fn replace_selection_produces_a_replace_action() {
        let target = version(ModSource::Modrinth, "bop", "v-1201");
        let selections = McMigrationSelections {
            replace: vec![ReplaceSelection {
                old_sha1: "bop-old".into(),
                target: target.clone(),
            }],
            new_dependencies: vec![],
            stranded: vec![],
        };
        let actions = resolve_migration_selections(&selections);
        assert_eq!(
            actions,
            vec![MigrationAction::Replace {
                old_sha1: "bop-old".into(),
                target,
            }]
        );
    }

    #[test]
    fn new_dependency_selection_produces_an_install_action() {
        let target = version(ModSource::Modrinth, "glitchcore", "g2");
        let selections = McMigrationSelections {
            replace: vec![],
            new_dependencies: vec![target.clone()],
            stranded: vec![],
        };
        let actions = resolve_migration_selections(&selections);
        assert_eq!(
            actions,
            vec![MigrationAction::InstallNewDependency { target }]
        );
    }

    /// THE LOAD-BEARING TEST. Reproduces the reported instance's shape:
    /// BiomesOPlenty is a `replaceable` row the user approved, and its
    /// chosen `target` — exactly like the real Modrinth listing — declares a
    /// MANDATORY required dependency on `terrablender` in `ModVersion::deps`.
    /// TerraBlender's own (separate) stranded row is explicitly set to
    /// `Keep`, and no `new_dependencies` row for it was accepted.
    ///
    /// A per-row `mods_update_one` call would resolve BoP's declared deps
    /// afresh, outside the plan the user reviewed — and before 2026-09-28 it
    /// installed them unpruned, landing a second `terrablender` jar next to
    /// the one the user chose to keep: the duplicate-modId FML abort this task
    /// exists to prevent. The produced action set must contain ONLY the BoP
    /// replacement — nothing that installs, mentions, or otherwise touches
    /// terrablender.
    #[test]
    fn replace_never_pulls_in_a_kept_dependency_from_target_deps() {
        use crate::mods::platform::{DepKind, DepProjectRef, ModDepLink};

        let mut bop_target = version(ModSource::Modrinth, "bop", "v-1201");
        bop_target.deps = vec![ModDepLink {
            kind: DepKind::Required,
            project_ref: DepProjectRef::Modrinth {
                project_id: "terrablender".into(),
                version_id: None,
            },
        }];

        let selections = McMigrationSelections {
            replace: vec![ReplaceSelection {
                old_sha1: "bop-old".into(),
                target: bop_target.clone(),
            }],
            new_dependencies: vec![], // nothing accepted for terrablender
            stranded: vec![StrandedSelection {
                sha1: "terrablender-old".into(),
                disposition: StrandedDisposition::Keep,
            }],
        };

        let actions = resolve_migration_selections(&selections);

        assert_eq!(
            actions,
            vec![MigrationAction::Replace {
                old_sha1: "bop-old".into(),
                target: bop_target,
            }],
            "expected only the BoP replace action — no terrablender install"
        );
        assert!(
            !actions.iter().any(|a| matches!(
                a,
                MigrationAction::InstallNewDependency { target }
                    if target.project_id == "terrablender"
            )),
            "terrablender must never be installed when its stranded row is Keep"
        );
    }

    #[test]
    fn empty_selections_produce_no_actions() {
        assert!(resolve_migration_selections(&McMigrationSelections::default()).is_empty());
    }

    #[test]
    fn per_mod_failure_is_representable_alongside_successes_in_the_report() {
        // The report type must be able to say "this row succeeded, this row
        // did not" within the SAME report — never an all-or-nothing shape.
        let report = McMigrationReport {
            outcomes: vec![
                McMigrationRowOutcome::Replaced {
                    old_sha1: "bop-old".into(),
                    name: "Biomes O' Plenty".into(),
                    new_sha1: "bop-new".into(),
                },
                McMigrationRowOutcome::Failed {
                    name: "Glitchcore".into(),
                    error: crate::error::Error::ModsSha1Unavailable,
                },
            ],
        };
        assert_eq!(report.outcomes.len(), 2);
        assert!(matches!(
            report.outcomes[0],
            McMigrationRowOutcome::Replaced { .. }
        ));
        assert!(matches!(
            report.outcomes[1],
            McMigrationRowOutcome::Failed { .. }
        ));
    }
}
