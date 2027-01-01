//! One search for the mod that breaks the game, as it is kept on disk, and
//! what may happen to it next. What to launch is never stored: it follows from
//! the mods and the answers ([`crate::bisect::search`]), so a search that was
//! continued later or had an answer changed runs the same code as any other.
//! Spec 2027-01-01 §5, §6.

use std::path::Path;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::bisect::crash::{self, Crash, Signature};
use crate::bisect::search::{self, End, Fact, Launch, SearchInput, Set, Step, StepKind, Verdict};
use crate::error::{Error, Result};
use crate::instances::schema::{InstanceFile, LoaderKind};

pub const VERSION: u32 = 1;

/// This run of Lucerna: a test launch it started is known to the process
/// registry, one of an earlier run is not.
pub static THIS_LAUNCHER: LazyLock<String> = LazyLock::new(crate::instances::ids::new_id);

/// What the user is looking for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum Symptom {
    /// The game crashes.
    Crash,
    /// It runs, but something in it is wrong.
    Misbehaves,
}

/// The user's answer to "is the problem there?".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    Problem,
    NoProblem,
    DontCount,
}

impl From<Said> for Verdict {
    fn from(said: Said) -> Self {
        match said {
            Said::Problem => Verdict::Bad,
            Said::NoProblem => Verdict::Good,
            Said::DontCount => Verdict::Skip,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchedMod {
    pub sha1: String,
    pub filename: String,
    pub name: String,
    pub version: Option<String>,
}

/// The instance's launch settings when the search began. Every test launch runs
/// with these: a change between two of them would bend the answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pinned {
    pub mc_version: String,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    pub max_heap_mb: u32,
    pub min_heap_mb: Option<u32>,
    pub extra_jvm_args: String,
    pub java: Option<crate::java::JavaChoice>,
}

impl Pinned {
    pub fn of(i: &InstanceFile) -> Self {
        Self {
            mc_version: i.mc_version.clone(),
            loader: i.loader,
            loader_version: i.loader_version.clone(),
            max_heap_mb: i.max_heap_mb,
            min_heap_mb: i.min_heap_mb,
            extra_jvm_args: i.extra_jvm_args.clone(),
            java: i.java.clone(),
        }
    }

    pub fn apply_to(&self, i: &mut InstanceFile) {
        i.max_heap_mb = self.max_heap_mb;
        i.min_heap_mb = self.min_heap_mb;
        i.extra_jvm_args = self.extra_jvm_args.clone();
        i.java = self.java.clone();
    }

    /// The game the instance runs is still the one that was searched.
    pub fn same_game(&self, i: &InstanceFile) -> bool {
        self.mc_version == i.mc_version
            && self.loader == i.loader
            && self.loader_version == i.loader_version
    }
}

/// How a test launch ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exit {
    /// `Some`: it crashed.
    pub crash: Option<Crash>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub on: Set,
    pub kind: StepKind,
    pub said: Said,
    /// Counted by Lucerna itself.
    pub auto: bool,
    pub exit: Exit,
}

/// Where the current test launch is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Trial {
    Idle,
    /// Written before the game is started: a launcher that dies right after
    /// cannot tell whether the game runs.
    Starting {
        on: Set,
        launcher: String,
    },
    Running {
        on: Set,
        pid: u32,
        launcher: String,
    },
    /// It is over, and the user has not said what they saw.
    Exited {
        on: Set,
        exit: Exit,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    pub symptom: Symptom,
    pub world: Option<String>,
    pub pinned: Pinned,
    /// By number in the search.
    pub mods: Vec<SearchedMod>,
    pub requires: Vec<Vec<Vec<usize>>>,
    pub first: Vec<usize>,
    pub suspects: Vec<usize>,
    /// The size of the copy: what every rebuild goes through.
    pub base_bytes: u64,
    /// See [`crate::bisect::trial::Tally`].
    pub always_on: u64,
    pub skipped: u64,
    /// The newest crash of the instance itself when the search began.
    pub previous: Option<Signature>,
    pub answers: Vec<Answer>,
    pub partner_asked: bool,
    pub trial: Trial,
}

/// What the user is asked after a test launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum Question {
    /// The game was closed normally.
    Closed,
    /// It crashed like the crash being searched for. Asked only when the user
    /// took back an answer Lucerna had given.
    SameCrash,
    DifferentCrash,
    /// It crashed, and there is nothing to compare by.
    UnknownCrash,
    /// It crashed while the search is for something else.
    CrashInstead,
}

/// What a look at the file gives. "Cannot be read" is never "no search".
#[derive(Debug)]
pub enum Loaded {
    None,
    Unreadable,
    Session(Box<Session>),
}

pub fn load(path: &Path) -> Loaded {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::None,
        Err(e) => {
            crate::diag!("[bisect] could not read {}: {e}", path.display());
            return Loaded::Unreadable;
        }
    };
    match serde_json::from_slice::<Session>(&bytes) {
        Ok(s) if s.version == VERSION && s.is_sound() => Loaded::Session(Box::new(s)),
        Ok(s) => {
            crate::diag!(
                "[bisect] {} is of version {} or damaged",
                path.display(),
                s.version
            );
            Loaded::Unreadable
        }
        Err(e) => {
            crate::diag!("[bisect] could not understand {}: {e}", path.display());
            Loaded::Unreadable
        }
    }
}

pub fn save(path: &Path, session: &Session) -> Result<()> {
    let bytes =
        serde_json::to_vec_pretty(session).map_err(|e| Error::io(path.display().to_string(), e))?;
    crate::atomic_file::replace(path, &bytes)
        .map_err(|(at, e)| Error::io(at.display().to_string(), e))
}

impl Session {
    /// Every number names a mod of this search.
    fn is_sound(&self) -> bool {
        let n = self.mods.len();
        let known = |m: &usize| *m < n;
        let trial = match &self.trial {
            Trial::Idle => true,
            Trial::Starting { on, .. } | Trial::Running { on, .. } | Trial::Exited { on, .. } => {
                on.iter().all(known)
            }
        };
        trial
            && self.requires.len() == n
            && self.requires.iter().flatten().flatten().all(known)
            && self.first.iter().all(known)
            && self.suspects.iter().all(known)
            && self.answers.iter().all(|a| a.on.iter().all(known))
    }

    pub fn input(&self) -> SearchInput {
        SearchInput {
            requires: self.requires.clone(),
            first: self.first.clone(),
            suspects: self.suspects.clone(),
        }
    }

    fn facts(&self) -> Vec<Fact> {
        self.answers
            .iter()
            .map(|a| Fact {
                on: a.on.clone(),
                verdict: a.said.into(),
            })
            .collect()
    }

    pub fn step(&self) -> Step {
        search::next(&self.input(), &self.facts(), self.partner_asked)
    }

    /// What the partner step would take, when it can be offered.
    pub fn partner_offer(&self) -> Option<Launch> {
        if self.partner_asked || !matches!(self.step(), Step::End(End::Found(_))) {
            return None;
        }
        match search::next(&self.input(), &self.facts(), true) {
            Step::Launch(l) => Some(l),
            Step::End(_) => None,
        }
    }

    /// Takes what the next test launch runs with. After "the problem did not
    /// appear", launching again asks the first question anew.
    pub fn next_launch(&mut self) -> Result<Launch> {
        if self.step() == Step::End(End::NotReproduced) {
            self.answers.pop();
        }
        match self.step() {
            Step::Launch(l) => Ok(l),
            Step::End(_) => Err(Error::BisectNothingToDo),
        }
    }

    pub fn starting(&mut self, launch: &Launch) {
        self.trial = Trial::Starting {
            on: launch.on.clone(),
            launcher: THIS_LAUNCHER.clone(),
        };
    }

    pub fn running(&mut self, pid: u32) {
        if let Trial::Starting { on, launcher } = &self.trial {
            self.trial = Trial::Running {
                on: on.clone(),
                pid,
                launcher: launcher.clone(),
            };
        }
    }

    /// The game did not start: the same launch is offered again.
    pub fn not_started(&mut self) {
        self.trial = Trial::Idle;
    }

    /// The test launch is over. Lucerna counts the crash being searched for
    /// itself; everything else waits for the user.
    pub fn exited(&mut self, exit: Exit) {
        let (Trial::Starting { on, .. } | Trial::Running { on, .. }) = &self.trial else {
            return;
        };
        self.trial = Trial::Exited {
            on: on.clone(),
            exit,
        };
        if self.is_the_one() {
            self.record(Said::Problem, true);
        }
    }

    fn is_the_one(&self) -> bool {
        let Trial::Exited {
            exit: Exit { crash: Some(c) },
            ..
        } = &self.trial
        else {
            return false;
        };
        self.symptom == Symptom::Crash
            && match &c.signature {
                None => false,
                // The first launch of a search nothing is known for: the crash
                // the user came with is the one they get.
                Some(_) if self.answers.is_empty() && self.previous.is_none() => true,
                Some(s) => self.looked_for().iter().any(|known| crash::same(known, s)),
            }
    }

    /// The crashes that count as the problem: what the user (or Lucerna)
    /// confirmed, and before the first answer the instance's own last crash.
    fn looked_for(&self) -> Vec<&Signature> {
        if self.answers.is_empty() {
            return self.previous.iter().collect();
        }
        self.answers
            .iter()
            .filter(|a| a.said == Said::Problem)
            .filter_map(|a| a.exit.crash.as_ref()?.signature.as_ref())
            .collect()
    }

    /// The launch that waits for an answer, and what to ask about it.
    pub fn question(&self) -> Option<(Launch, &Exit, Question)> {
        let Trial::Exited { on, exit } = &self.trial else {
            return None;
        };
        let launch = match self.step() {
            Step::Launch(l) if l.on == *on => l,
            // A later version of the search asks for something else here: what
            // that launch showed is of no use to it.
            _ => return None,
        };
        let question = match &exit.crash {
            None => Question::Closed,
            Some(_) if self.symptom == Symptom::Misbehaves => Question::CrashInstead,
            Some(c) => match &c.signature {
                Some(s) if !self.looked_for().is_empty() => {
                    if self.looked_for().iter().any(|known| crash::same(known, s)) {
                        Question::SameCrash
                    } else {
                        Question::DifferentCrash
                    }
                }
                _ => Question::UnknownCrash,
            },
        };
        Some((launch, exit, question))
    }

    pub fn answer(&mut self, said: Said) -> Result<()> {
        if self.question().is_none() {
            return Err(Error::BisectNothingToDo);
        }
        self.record(said, false);
        Ok(())
    }

    fn record(&mut self, said: Said, auto: bool) {
        let Some((launch, exit, _)) = self.question() else {
            return;
        };
        let answer = Answer {
            on: launch.on,
            kind: launch.kind,
            said,
            auto,
            exit: exit.clone(),
        };
        self.answers.push(answer);
        self.trial = Trial::Idle;
    }

    /// Takes the last answer back and asks its question again. The caller makes
    /// sure that no test launch runs.
    pub fn undo(&mut self) -> Result<()> {
        let last = self.answers.pop().ok_or(Error::BisectNothingToDo)?;
        if last.kind != StepKind::Partner {
            self.partner_asked = false;
        }
        self.trial = Trial::Exited {
            on: last.on,
            exit: last.exit,
        };
        Ok(())
    }

    pub fn ask_partner(&mut self) -> Result<()> {
        if self.partner_offer().is_none() {
            return Err(Error::BisectNothingToDo);
        }
        self.partner_asked = true;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bisect::crash::CrashKind;

    pub(crate) fn instance() -> InstanceFile {
        serde_json::from_value(serde_json::json!({
            "id": "i", "name": "I", "mc_version": "1.21.1", "loader": "fabric",
            "loader_version": "0.16.0", "max_heap_mb": 4096, "extra_jvm_args": "-Da=b",
            "created_unix_ms": 0.0
        }))
        .unwrap()
    }

    pub(crate) fn session(mods: usize, symptom: Symptom) -> Session {
        Session {
            version: VERSION,
            symptom,
            world: None,
            pinned: Pinned::of(&instance()),
            mods: (0..mods)
                .map(|i| SearchedMod {
                    sha1: format!("sha{i}"),
                    filename: format!("m{i}.jar"),
                    name: format!("M{i}"),
                    version: None,
                })
                .collect(),
            requires: vec![Vec::new(); mods],
            first: Vec::new(),
            suspects: Vec::new(),
            base_bytes: 0,
            always_on: 0,
            skipped: 0,
            previous: None,
            answers: Vec::new(),
            partner_asked: false,
            trial: Trial::Idle,
        }
    }

    fn sig(frame: &str) -> Signature {
        Signature {
            kind: CrashKind::Java,
            class: "java.lang.NullPointerException".into(),
            frame: Some(frame.into()),
            message: "m".into(),
            lines: Vec::new(),
        }
    }

    pub(crate) fn crashed(frame: &str) -> Exit {
        Exit {
            crash: Some(Crash {
                signature: Some(sig(frame)),
                headline: Some(format!("NPE at {frame}")),
                named: Vec::new(),
            }),
        }
    }

    fn crashed_blank() -> Exit {
        Exit {
            crash: Some(Crash {
                signature: None,
                headline: None,
                named: Vec::new(),
            }),
        }
    }

    const CLOSED: Exit = Exit { crash: None };

    /// One test launch as the launcher runs it.
    fn launch(s: &mut Session, exit: Exit) -> Option<Question> {
        let l = s.next_launch().unwrap();
        s.starting(&l);
        s.running(7);
        s.exited(exit);
        s.question().map(|(_, _, q)| q)
    }

    fn last(s: &Session) -> (Said, bool) {
        let a = s.answers.last().unwrap();
        (a.said, a.auto)
    }

    #[test]
    fn the_first_crash_is_the_one_to_look_for_when_none_is_known() {
        let mut s = session(4, Symptom::Crash);
        assert_eq!(launch(&mut s, crashed("a")), None);
        assert_eq!(last(&s), (Said::Problem, true));
        assert_eq!(s.trial, Trial::Idle);
        // Same again: counted. Different: asked.
        assert_eq!(launch(&mut s, crashed("b")), Some(Question::DifferentCrash));
        s.answer(Said::DontCount).unwrap();
        assert_eq!(launch(&mut s, crashed("a")), None);
        assert_eq!(last(&s), (Said::Problem, true));
    }

    #[test]
    fn the_first_crash_is_compared_with_the_last_one_of_the_instance() {
        let mut same = session(4, Symptom::Crash);
        same.previous = Some(sig("a"));
        assert_eq!(launch(&mut same, crashed("a")), None);

        let mut other = session(4, Symptom::Crash);
        other.previous = Some(sig("a"));
        assert_eq!(
            launch(&mut other, crashed("b")),
            Some(Question::DifferentCrash)
        );
        // "Yes, look for this one": from now on it is the one.
        other.answer(Said::Problem).unwrap();
        assert_eq!(
            launch(&mut other, crashed("a")),
            Some(Question::DifferentCrash)
        );
        other.answer(Said::DontCount).unwrap();
        assert_eq!(launch(&mut other, crashed("b")), None);
        assert_eq!(last(&other), (Said::Problem, true));
    }

    #[test]
    fn saying_no_to_another_first_crash_ends_as_not_reproduced() {
        let mut s = session(4, Symptom::Crash);
        s.previous = Some(sig("a"));
        launch(&mut s, crashed("b"));
        s.answer(Said::NoProblem).unwrap();
        assert_eq!(s.step(), Step::End(End::NotReproduced));
    }

    #[test]
    fn a_crash_that_says_nothing_is_always_asked_about() {
        let mut s = session(4, Symptom::Crash);
        assert_eq!(
            launch(&mut s, crashed_blank()),
            Some(Question::UnknownCrash)
        );
        s.answer(Said::Problem).unwrap();
        assert_eq!(
            launch(&mut s, crashed_blank()),
            Some(Question::UnknownCrash)
        );
        // The first crash the user confirms that can be compared is the one.
        s.answer(Said::DontCount).unwrap();
        assert_eq!(launch(&mut s, crashed("a")), Some(Question::UnknownCrash));
        s.answer(Said::Problem).unwrap();
        assert_eq!(launch(&mut s, crashed("a")), None);
    }

    #[test]
    fn a_crash_the_user_called_the_same_is_counted_from_then_on() {
        let mut s = session(8, Symptom::Crash);
        launch(&mut s, crashed("a"));
        assert_eq!(launch(&mut s, CLOSED), Some(Question::Closed));
        s.answer(Said::NoProblem).unwrap();
        assert_eq!(launch(&mut s, crashed("b")), Some(Question::DifferentCrash));
        s.answer(Said::Problem).unwrap();
        assert_eq!(launch(&mut s, crashed("b")), None);
        assert_eq!(launch(&mut s, crashed("a")), None);
    }

    #[test]
    fn a_crash_the_user_did_not_count_is_asked_about_again() {
        let mut s = session(8, Symptom::Crash);
        launch(&mut s, crashed("a"));
        launch(&mut s, CLOSED);
        s.answer(Said::NoProblem).unwrap();
        for _ in 0..2 {
            assert_eq!(launch(&mut s, crashed("b")), Some(Question::DifferentCrash));
            s.answer(Said::DontCount).unwrap();
        }
    }

    #[test]
    fn a_closed_game_is_always_the_users_to_judge() {
        for symptom in [Symptom::Crash, Symptom::Misbehaves] {
            let mut s = session(4, symptom);
            assert_eq!(launch(&mut s, CLOSED), Some(Question::Closed));
            s.answer(Said::Problem).unwrap();
            assert_eq!(last(&s), (Said::Problem, false));
        }
    }

    #[test]
    fn nothing_is_counted_by_itself_when_the_problem_is_no_crash() {
        let mut s = session(4, Symptom::Misbehaves);
        s.previous = Some(sig("a"));
        assert_eq!(launch(&mut s, crashed("a")), Some(Question::CrashInstead));
        s.answer(Said::Problem).unwrap();
        assert_eq!(launch(&mut s, crashed("a")), Some(Question::CrashInstead));
    }

    #[test]
    fn an_answer_needs_a_question() {
        let mut s = session(4, Symptom::Crash);
        assert!(s.answer(Said::Problem).is_err());
        let l = s.next_launch().unwrap();
        s.starting(&l);
        s.running(7);
        assert!(s.answer(Said::Problem).is_err());
        assert!(s.ask_partner().is_err());
        // Nothing was answered yet.
        assert!(s.undo().is_err());
    }

    #[test]
    fn a_launch_that_was_cut_short_is_offered_again() {
        let mut s = session(4, Symptom::Crash);
        launch(&mut s, crashed("a"));
        let wanted = s.next_launch().unwrap();
        s.starting(&wanted);
        assert_eq!(s.next_launch().unwrap(), wanted);
        s.running(7);
        assert_eq!(s.next_launch().unwrap(), wanted);
        s.not_started();
        assert_eq!(s.trial, Trial::Idle);
        assert_eq!(s.next_launch().unwrap(), wanted);
    }

    #[test]
    fn launching_again_instead_of_answering_repeats_the_set() {
        let mut s = session(8, Symptom::Misbehaves);
        launch(&mut s, CLOSED);
        let asked = s.question().unwrap().0;
        assert_eq!(s.next_launch().unwrap(), asked);
        assert!(s.answers.is_empty());
    }

    #[test]
    fn after_not_reproduced_the_first_launch_can_be_repeated() {
        let mut s = session(4, Symptom::Crash);
        launch(&mut s, CLOSED);
        s.answer(Said::NoProblem).unwrap();
        assert_eq!(s.step(), Step::End(End::NotReproduced));
        assert_eq!(launch(&mut s, crashed("a")), None);
        assert_eq!(s.answers.len(), 1);
    }

    #[test]
    fn a_taken_back_answer_asks_the_same_question_without_a_launch() {
        let mut s = session(8, Symptom::Crash);
        launch(&mut s, crashed("a"));
        launch(&mut s, CLOSED);
        s.answer(Said::NoProblem).unwrap();
        launch(&mut s, crashed("b"));
        let (asked, exit, _) = s.question().unwrap();
        let (asked, exit) = (asked, exit.clone());
        s.answer(Said::Problem).unwrap();
        s.undo().unwrap();
        let (again, same_exit, question) = s.question().unwrap();
        assert_eq!((again, same_exit), (asked, &exit));
        assert_eq!(question, Question::DifferentCrash);
        s.answer(Said::DontCount).unwrap();
        // Its crash is not one to look for any more.
        assert_eq!(launch(&mut s, crashed("b")), Some(Question::DifferentCrash));
    }

    #[test]
    fn an_answer_lucerna_gave_can_be_taken_back_too() {
        let mut s = session(8, Symptom::Crash);
        launch(&mut s, crashed("a"));
        s.undo().unwrap();
        // The only crash on record was the one taken back.
        assert_eq!(s.question().unwrap().2, Question::UnknownCrash);
        s.answer(Said::Problem).unwrap();
        launch(&mut s, CLOSED);
        s.answer(Said::NoProblem).unwrap();
        launch(&mut s, crashed("a"));
        s.undo().unwrap();
        assert_eq!(s.question().unwrap().2, Question::SameCrash);
    }

    #[test]
    fn taking_back_an_older_answer_closes_the_partner_question() {
        let mut s = session(2, Symptom::Crash);
        // Mod 1 alone is the cause.
        while let Step::Launch(l) = s.step() {
            let bad = l.on.contains(&1);
            if launch(&mut s, if bad { crashed("a") } else { CLOSED }).is_some() {
                s.answer(Said::NoProblem).unwrap();
            }
        }
        assert!(matches!(s.step(), Step::End(End::Found(_))));
        assert!(s.partner_offer().is_some());
        s.ask_partner().unwrap();
        assert!(s.partner_offer().is_none());
        assert!(matches!(s.step(), Step::Launch(l) if l.kind == StepKind::Partner));
        s.undo().unwrap();
        assert!(!s.partner_asked);
    }

    #[test]
    fn it_is_read_back_as_it_was_written() {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("session.json");
        assert!(matches!(load(&path), Loaded::None));
        let mut s = session(3, Symptom::Crash);
        s.previous = Some(sig("z"));
        launch(&mut s, crashed("a"));
        launch(&mut s, CLOSED);
        save(&path, &s).unwrap();
        match load(&path) {
            Loaded::Session(read) => assert_eq!(*read, s),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_cannot_be_read_is_not_no_search() {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("session.json");
        std::fs::write(&path, "{ half").unwrap();
        assert!(matches!(load(&path), Loaded::Unreadable));
        // Written by a later Lucerna.
        let mut value = serde_json::to_value(session(1, Symptom::Crash)).unwrap();
        value["version"] = 2.into();
        std::fs::write(&path, value.to_string()).unwrap();
        assert!(matches!(load(&path), Loaded::Unreadable));
        // A number out of range would be a panic later.
        let mut s = session(2, Symptom::Crash);
        s.suspects = vec![5];
        save(&path, &s).unwrap();
        assert!(matches!(load(&path), Loaded::Unreadable));
        assert!(matches!(
            load(&crate::content_root::test_links::unstattable(td.path())),
            Loaded::Unreadable
        ));
    }

    #[test]
    fn the_settings_of_the_first_launch_stay() {
        let before = instance();
        let pinned = Pinned::of(&before);
        let mut now = instance();
        now.max_heap_mb = 512;
        now.min_heap_mb = Some(64);
        now.extra_jvm_args = String::new();
        assert!(pinned.same_game(&now));
        pinned.apply_to(&mut now);
        assert_eq!(Pinned::of(&now), pinned);
        now.loader_version = Some("0.17.0".into());
        assert!(!pinned.same_game(&now));
    }
}
