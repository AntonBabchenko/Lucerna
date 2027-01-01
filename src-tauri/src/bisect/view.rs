//! A search as the window shows it.

use serde::Serialize;

use crate::bisect::search::{Culprit, Cure, End, Launch, Partner, Set, Step, StepKind};
use crate::bisect::session::{Loaded, Question, Said, Session, Symptom, Trial};
use crate::instances::schema::InstanceFile;

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BisectState {
    None,
    /// There is a record, and it cannot be read: all that is left is to delete
    /// the copy.
    Unreadable,
    Search {
        search: Box<BisectView>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct BisectView {
    pub symptom: Symptom,
    pub world: Option<String>,
    pub mods: u32,
    pub always_on: f64,
    pub skipped: f64,
    pub answers: Vec<AnswerView>,
    /// The answer that was given last can be taken back now.
    pub can_undo: bool,
    pub phase: BisectPhase,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct AnswerView {
    pub step: StepKind,
    /// Mods that were on.
    pub on: u32,
    pub said: Said,
    /// Counted by Lucerna itself.
    pub auto: bool,
    pub crash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BisectPhase {
    Ready {
        launch: LaunchView,
        /// The launch was started before, and Lucerna was closed meanwhile.
        interrupted: bool,
    },
    /// The launch folder is being built, or the game is starting.
    Preparing {
        launch: LaunchView,
    },
    Running {
        launch: LaunchView,
    },
    Question {
        launch: LaunchView,
        question: Question,
        crash: Option<String>,
    },
    End {
        end: EndView,
    },
    /// The instance has another Minecraft or loader now: the search can only
    /// be ended.
    InstanceChanged,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct LaunchView {
    /// From 1.
    pub number: u32,
    pub step: StepKind,
    /// Launches left, this one included: an estimate.
    pub left: u32,
    pub on: u32,
    /// Mods the cause is still among.
    pub suspicion: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EndView {
    NotReproduced,
    NotMods,
    CouldNotTell,
    Found {
        culprits: Vec<CulpritView>,
        cure: CureView,
        /// Turning this one off alone is enough for all of them.
        shared_partner: Option<Vec<BisectMod>>,
        /// What it would take to look for the other half of a conflict, when
        /// that can be asked.
        partner_launches: Option<u32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum CureView {
    Confirmed,
    Unchecked,
    StillThere,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct CulpritView {
    pub mods: Vec<BisectMod>,
    /// The cause is among these; they could not be told apart.
    pub group: bool,
    pub partner: PartnerView,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PartnerView {
    NotAsked,
    Alone,
    With { mods: Vec<PartnerModView> },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct PartnerModView {
    pub mods: Vec<BisectMod>,
    pub group: bool,
    /// Turning it off alone is enough. `null`: not known.
    pub enough: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct BisectMod {
    pub sha1: String,
    pub filename: String,
    pub name: String,
    pub version: Option<String>,
}

/// What the launcher knows about the instance now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Live {
    /// The launch folder is being built, or the game is starting.
    pub launching: bool,
    /// The process that runs under the instance's id.
    pub pid: Option<u32>,
}

pub fn state(loaded: Loaded, instance: &InstanceFile, live: Live) -> BisectState {
    match loaded {
        Loaded::None => BisectState::None,
        Loaded::Unreadable => BisectState::Unreadable,
        Loaded::Session(s) => BisectState::Search {
            search: Box::new(view(&s, instance, live)),
        },
    }
}

/// Whether the game of the last test launch is the one that runs now. The
/// instance's own game does not count: the search may be answered meanwhile.
pub fn trial_runs(loaded: &Loaded, live: Live) -> bool {
    matches!(loaded, Loaded::Session(s) if runs(s, live))
}

fn runs(s: &Session, live: Live) -> bool {
    matches!(s.trial, Trial::Running { pid, .. } if live.pid == Some(pid))
}

fn view(s: &Session, instance: &InstanceFile, live: Live) -> BisectView {
    let phase = phase(s, instance, live);
    BisectView {
        symptom: s.symptom,
        world: s.world.clone(),
        mods: s.mods.len() as u32,
        always_on: s.always_on as f64,
        skipped: s.skipped as f64,
        answers: s
            .answers
            .iter()
            .map(|a| AnswerView {
                step: a.kind,
                on: a.on.len() as u32,
                said: a.said,
                auto: a.auto,
                crash: a.exit.crash.as_ref().and_then(|c| c.headline.clone()),
            })
            .collect(),
        can_undo: !s.answers.is_empty()
            && matches!(
                phase,
                BisectPhase::Ready { .. } | BisectPhase::Question { .. } | BisectPhase::End { .. }
            ),
        phase,
    }
}

fn phase(s: &Session, instance: &InstanceFile, live: Live) -> BisectPhase {
    let running = runs(s, live);
    if !running && !live.launching && !s.pinned.same_game(instance) {
        return BisectPhase::InstanceChanged;
    }
    let launch = match s.step() {
        Step::Launch(l) => l,
        Step::End(end) => {
            return BisectPhase::End {
                end: end_view(s, end),
            }
        }
    };
    let seen = launch_view(s, &launch);
    if running {
        return BisectPhase::Running { launch: seen };
    }
    if live.launching {
        return BisectPhase::Preparing { launch: seen };
    }
    if let Some((_, exit, question)) = s.question() {
        return BisectPhase::Question {
            launch: seen,
            question,
            crash: exit.crash.as_ref().and_then(|c| c.headline.clone()),
        };
    }
    BisectPhase::Ready {
        launch: seen,
        interrupted: matches!(s.trial, Trial::Starting { .. } | Trial::Running { .. }),
    }
}

fn launch_view(s: &Session, l: &Launch) -> LaunchView {
    LaunchView {
        number: s.answers.len() as u32 + 1,
        step: l.kind,
        left: l.left as u32,
        on: l.on.len() as u32,
        suspicion: l.suspicion.len() as u32,
    }
}

fn end_view(s: &Session, end: End) -> EndView {
    let found = match end {
        End::NotReproduced => return EndView::NotReproduced,
        End::NotMods => return EndView::NotMods,
        End::CouldNotTell => return EndView::CouldNotTell,
        End::Found(f) => f,
    };
    EndView::Found {
        culprits: found.culprits.iter().map(|c| culprit(s, c)).collect(),
        cure: match found.cure {
            Cure::Confirmed => CureView::Confirmed,
            Cure::Unchecked => CureView::Unchecked,
            Cure::StillThere => CureView::StillThere,
        },
        shared_partner: found.shared_partner.as_ref().map(|m| mods(s, m)),
        partner_launches: s.partner_offer().map(|l| l.left as u32),
    }
}

fn culprit(s: &Session, c: &Culprit) -> CulpritView {
    CulpritView {
        mods: mods(s, &c.mods),
        group: c.group,
        partner: match &c.partner {
            Partner::NotAsked => PartnerView::NotAsked,
            Partner::Alone => PartnerView::Alone,
            Partner::Unknown => PartnerView::Unknown,
            Partner::With(with) => PartnerView::With {
                mods: with
                    .iter()
                    .map(|p| PartnerModView {
                        mods: mods(s, &p.mods),
                        group: p.group,
                        enough: p.enough,
                    })
                    .collect(),
            },
        },
    }
}

fn mods(s: &Session, set: &Set) -> Vec<BisectMod> {
    set.iter()
        .map(|&m| {
            let m = &s.mods[m];
            BisectMod {
                sha1: m.sha1.clone(),
                filename: m.filename.clone(),
                name: m.name.clone(),
                version: m.version.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bisect::session::tests::{crashed, instance, session};
    use crate::bisect::session::Exit;

    fn phase_of(s: &Session, live: Live) -> BisectPhase {
        phase(s, &instance(), live)
    }

    const AWAY: Live = Live {
        launching: false,
        pid: None,
    };

    #[test]
    fn each_state_of_a_launch_is_shown() {
        let mut s = session(4, Symptom::Crash);
        assert!(matches!(
            phase_of(&s, AWAY),
            BisectPhase::Ready {
                launch: LaunchView {
                    number: 1,
                    on: 4,
                    ..
                },
                interrupted: false
            }
        ));
        let building = Live {
            launching: true,
            pid: None,
        };
        assert!(matches!(
            phase_of(&s, building),
            BisectPhase::Preparing { .. }
        ));
        let l = s.next_launch().unwrap();
        s.starting(&l);
        assert!(matches!(
            phase_of(&s, building),
            BisectPhase::Preparing { .. }
        ));
        s.running(7);
        let runs = Live {
            launching: false,
            pid: Some(7),
        };
        assert!(matches!(phase_of(&s, runs), BisectPhase::Running { .. }));
        // Lucerna was restarted; or the user plays the instance itself.
        for live in [
            AWAY,
            Live {
                launching: false,
                pid: Some(8),
            },
        ] {
            assert!(matches!(
                phase_of(&s, live),
                BisectPhase::Ready {
                    interrupted: true,
                    ..
                }
            ));
        }
        s.exited(Exit { crash: None });
        assert!(matches!(
            phase_of(&s, AWAY),
            BisectPhase::Question {
                question: Question::Closed,
                crash: None,
                ..
            }
        ));
    }

    #[test]
    fn another_loader_ends_the_search_but_not_a_launch_that_runs() {
        let mut s = session(4, Symptom::Crash);
        let l = s.next_launch().unwrap();
        s.starting(&l);
        s.running(7);
        let mut other = instance();
        other.loader_version = Some("9".into());
        assert_eq!(phase(&s, &other, AWAY), BisectPhase::InstanceChanged);
        let runs = Live {
            launching: false,
            pid: Some(7),
        };
        assert!(matches!(
            phase(&s, &other, runs),
            BisectPhase::Running { .. }
        ));
    }

    #[test]
    fn an_answer_can_be_taken_back_except_while_a_launch_goes_on() {
        let mut s = session(4, Symptom::Crash);
        assert!(!view(&s, &instance(), AWAY).can_undo);
        let l = s.next_launch().unwrap();
        s.starting(&l);
        s.exited(crashed("a"));
        let seen = view(&s, &instance(), AWAY);
        assert!(seen.can_undo);
        assert_eq!(seen.answers.len(), 1);
        assert!(seen.answers[0].auto);
        assert_eq!(seen.answers[0].crash.as_deref(), Some("NPE at a"));
        let building = Live {
            launching: true,
            pid: None,
        };
        assert!(!view(&s, &instance(), building).can_undo);
    }
}
