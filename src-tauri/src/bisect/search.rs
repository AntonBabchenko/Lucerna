//! Which set of mods to launch next, and what the answers so far prove.
//!
//! Pure: the caller hands in what every mod needs and the facts already known
//! ("with exactly this set the problem is there / is not there / the launch
//! told nothing"), and gets the next launch or an end. Nothing is kept between
//! calls, so a resumed search and a changed answer are the normal path.
//!
//! The search is a binary search over PREFIXES of an order in which everything
//! a mod needs comes before it ([`Search::arrange`]): no launched set holds a
//! mod without a declared requirement of it. Spec 2027-01-01 §4.

use std::collections::BTreeSet;

/// Mods, as indices into [`SearchInput::requires`].
pub type Set = BTreeSet<usize>;

/// Launches that told nothing before a halving gives up and names a group.
const MAX_SKIPS: usize = 6;
/// Separate causes named before the search says "and it is still there".
const MAX_CULPRITS: usize = 5;
/// Mods one conflict may need before the partner search gives up.
const MAX_PARTNERS: usize = 5;

#[derive(Debug, Clone, Default)]
pub struct SearchInput {
    /// Per mod, per requirement: the mods that satisfy it, any one of them.
    /// A requirement nothing satisfies is left out by the builder: the set the
    /// user has already violates it.
    pub requires: Vec<Vec<Vec<usize>>>,
    /// Placed before every other mod that is free to go: libraries other mods
    /// need without declaring it.
    pub first: Vec<usize>,
    /// Likely causes. They go last, and the first cut is at their start.
    pub suspects: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The problem is not there.
    Good,
    /// The problem is there.
    Bad,
    /// The launch told nothing: it failed in a different way.
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub on: Set,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// Every mod on: does the problem show in the copy at all?
    All,
    /// No mods: is it a mod at all?
    None,
    Halve,
    /// Everything but what was found (and what needs it).
    Cure,
    /// With several causes: is this one needed?
    Needed,
    /// The same set once more: too much rests on that one answer.
    Recheck,
    /// What does the cause conflict with?
    Partner,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub on: Set,
    pub kind: StepKind,
    /// Launches left, this one included. An estimate: launches that tell
    /// nothing and further causes add to it.
    pub left: usize,
    /// The mods the cause is still among.
    pub suspicion: Set,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Launch(Launch),
    End(End),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Every mod on, and the problem did not show.
    NotReproduced,
    /// The problem is there without mods.
    NotMods,
    /// No launch was free of the problem, and the one without mods told nothing.
    CouldNotTell,
    Found(Found),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub culprits: Vec<Culprit>,
    pub cure: Cure,
    /// Several causes that all conflict with this one: turning it off alone was
    /// launched and the problem was gone.
    pub shared_partner: Option<Set>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Culprit {
    /// More than one without `group`: mods that need each other, which can only
    /// be switched together.
    pub mods: Set,
    /// The cause is among these; the launches between them told nothing.
    pub group: bool,
    pub partner: Partner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cure {
    /// Launched without them: the problem was gone.
    Confirmed,
    /// That launch told nothing.
    Unchecked,
    /// The problem is there without them too.
    StillThere,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Partner {
    NotAsked,
    /// It breaks the game with nothing but what it needs.
    Alone,
    /// The problem needs every one of these as well.
    With(Vec<PartnerMod>),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartnerMod {
    pub mods: Set,
    pub group: bool,
    /// Is turning this off alone a cure? `None`: not launched, or it told nothing.
    pub enough: Option<bool>,
}

/// The next launch, or the end, given everything known so far.
pub fn next(input: &SearchInput, facts: &[Fact], partner_asked: bool) -> Step {
    let search = Search { input, facts };
    match search.run(partner_asked) {
        Ok(end) => Step::End(end),
        Err(launch) => Step::Launch(*launch),
    }
}

struct Search<'a> {
    input: &'a SearchInput,
    facts: &'a [Fact],
}

/// `Err` is the launch whose answer is missing: it unwinds the whole run.
type Ask<T> = Result<T, Box<Launch>>;

/// A cause, the smallest set it is known to show in, and the set just below
/// that one, without the cause.
struct Cause {
    mods: Set,
    group: bool,
    bad: Set,
    good: Set,
}

impl Search<'_> {
    fn run(&self, partner_asked: bool) -> Ask<End> {
        let all: Set = (0..self.input.requires.len()).collect();
        let halvings = ceil_log2(all.len());
        match self.ask(&all, StepKind::All, 3 + halvings, &all)? {
            Verdict::Bad => {}
            Verdict::Good | Verdict::Skip => return Ok(End::NotReproduced),
        }
        if self.ask(&Set::new(), StepKind::None, 2 + halvings, &all)? == Verdict::Bad {
            return Ok(End::NotMods);
        }

        let mut causes: Vec<Cause> = Vec::new();
        let mut rest = all.clone();
        let cure = loop {
            let units = self.arrange(&rest, &Set::new());
            let cause = self.halve(&Set::new(), &units, StepKind::Halve, 1)?;
            // Two causes right above the same good set: either they are
            // neighbours, or the cause is inside that set and its answer was
            // wrong. Unchecked, that names one innocent mod after another.
            if causes.last().is_some_and(|c| c.good == cause.good) {
                self.ask_again(&cause.good, 2 + ceil_log2(cause.good.len()))?;
            }
            rest = self.without(&rest, &cause.mods);
            let suspicion = cause.mods.clone();
            causes.push(cause);
            let left = if causes.len() > 1 {
                1 + causes.len()
            } else {
                1
            };
            match self.ask(&rest, StepKind::Cure, left, &suspicion)? {
                Verdict::Good => break Cure::Confirmed,
                Verdict::Skip => break Cure::Unchecked,
                Verdict::Bad if causes.len() == MAX_CULPRITS => break Cure::StillThere,
                // Still no proof that the mods matter at all: stop here instead
                // of naming one mod after another.
                Verdict::Bad if !self.any_good() => break Cure::StillThere,
                Verdict::Bad => {}
            }
        };
        // The empty set told nothing and every other launch had the problem.
        if !self.any_good() {
            return Ok(End::CouldNotTell);
        }
        if cure == Cure::Confirmed {
            self.keep_needed(&all, &mut causes)?;
        }

        let mut partners = vec![Partner::NotAsked; causes.len()];
        let mut shared_partner = None;
        if partner_asked && cure == Cure::Confirmed {
            for (partner, cause) in partners.iter_mut().zip(&causes) {
                *partner = self.partner_of(cause)?;
            }
            if let [Partner::With(mods)] = partners.as_mut_slice() {
                for m in mods.iter_mut().filter(|m| !m.group) {
                    let on = self.without(&all, &m.mods);
                    m.enough = match self.ask(&on, StepKind::Partner, 1, &m.mods)? {
                        Verdict::Good => Some(true),
                        Verdict::Bad => Some(false),
                        Verdict::Skip => None,
                    };
                }
            } else {
                shared_partner = self.shared(&all, &partners)?;
            }
        }
        Ok(End::Found(Found {
            culprits: causes
                .into_iter()
                .zip(partners)
                .map(|(c, partner)| Culprit {
                    mods: c.mods,
                    group: c.group,
                    partner,
                })
                .collect(),
            cure,
            shared_partner,
        }))
    }

    /// Drops every cause the others make unnecessary: what one wrong answer let
    /// in. Each launch is the cure without that cause in it, so the set that is
    /// left at the end was itself launched and good.
    fn keep_needed(&self, all: &Set, causes: &mut Vec<Cause>) -> Ask<()> {
        let mut i = 0;
        while causes.len() > 1 && i < causes.len() {
            let others: Set = causes
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .flat_map(|(_, c)| c.mods.iter().copied())
                .collect();
            let on = self.without(all, &others);
            let left = causes.len() - i;
            match self.ask(&on, StepKind::Needed, left, &causes[i].mods)? {
                Verdict::Good => {
                    causes.remove(i);
                }
                Verdict::Bad | Verdict::Skip => {
                    // The launch that named it is the only one that says it is
                    // needed: a wrong answer there would keep an innocent mod.
                    if on == causes[i].bad {
                        self.ask_again(&on, left)?;
                    }
                    i += 1;
                }
            }
        }
        Ok(())
    }

    /// What else must be on for `cause` to show: halve what was on in the
    /// smallest set it is known to show in, until the mods found do it alone.
    fn partner_of(&self, cause: &Cause) -> Ask<Partner> {
        if cause.group {
            return Ok(Partner::Unknown);
        }
        let mut core = cause.mods.clone();
        let mut found: Vec<PartnerMod> = Vec::new();
        loop {
            let base = self.with_needs(&core, &cause.bad);
            let pool: Set = cause.bad.difference(&base).copied().collect();
            let left = 2 + ceil_log2(pool.len());
            let alone = self.ask(&base, StepKind::Partner, left, &pool)?;
            if alone == Verdict::Bad {
                break;
            }
            if pool.is_empty() || found.len() == MAX_PARTNERS {
                return Ok(Partner::Unknown);
            }
            let units = self.arrange(&pool, &base);
            let other = self.halve(&base, &units, StepKind::Partner, 1)?;
            // The mods so far may break the game without any other: only a good
            // launch with them on says that something is missing.
            if alone == Verdict::Skip && self.known(&other.good) != Some(Verdict::Good) {
                return Ok(Partner::Unknown);
            }
            core.extend(&other.mods);
            let group = other.group;
            found.push(PartnerMod {
                mods: other.mods,
                group,
                enough: None,
            });
            if group {
                break;
            }
        }
        Ok(if found.is_empty() {
            Partner::Alone
        } else {
            Partner::With(found)
        })
    }

    /// The one mod every cause conflicts with, when turning it off is a cure.
    fn shared(&self, all: &Set, partners: &[Partner]) -> Ask<Option<Set>> {
        let of = |p: &Partner| match p {
            Partner::With(mods) => mods
                .iter()
                .filter(|m| !m.group)
                .map(|m| m.mods.clone())
                .collect::<Vec<Set>>(),
            _ => Vec::new(),
        };
        let Some((first, others)) = partners.split_first() else {
            return Ok(None);
        };
        for mods in of(first) {
            if !others.iter().all(|p| of(p).contains(&mods)) {
                continue;
            }
            let on = self.without(all, &mods);
            if self.ask(&on, StepKind::Partner, 1, &mods)? == Verdict::Good {
                return Ok(Some(mods));
            }
        }
        Ok(None)
    }

    /// Binary search for the unit whose arrival brings the problem: `base` alone
    /// is not known to have it, `base` with all of `units` has it.
    fn halve(&self, base: &Set, units: &[Vec<usize>], kind: StepKind, after: usize) -> Ask<Cause> {
        let upto = |k: usize| -> Set {
            let mut on = base.clone();
            on.extend(units[..k].iter().flatten());
            on
        };
        let between =
            |lo: usize, hi: usize| -> Set { units[lo..hi].iter().flatten().copied().collect() };
        let (mut lo, mut hi) = (0, units.len());
        let mut skipped: BTreeSet<usize> = BTreeSet::new();
        let mut first_cut = self.tail_start(units);
        while let Some(cut) = first_cut.take().or_else(|| next_cut(lo, hi, &skipped)) {
            let left = ceil_log2(hi - lo) + after;
            match self.ask(&upto(cut), kind, left, &between(lo, hi))? {
                Verdict::Good => lo = cut,
                Verdict::Bad => hi = cut,
                Verdict::Skip => {
                    skipped.insert(cut);
                    if skipped.len() == MAX_SKIPS {
                        break;
                    }
                }
            }
        }
        Ok(Cause {
            mods: between(lo, hi),
            group: hi - lo > 1,
            bad: upto(hi),
            good: upto(lo),
        })
    }

    /// Where the suspects begin, when cutting there first is worth it: they are
    /// at most half of what is being searched.
    fn tail_start(&self, units: &[Vec<usize>]) -> Option<usize> {
        let members: Set = units.iter().flatten().copied().collect();
        let early = self.early(&members, &Set::new());
        let start = units
            .iter()
            .position(|u| u.iter().any(|m| !early.contains(m)))?;
        (start > 0 && (units.len() - start) * 2 <= units.len()).then_some(start)
    }

    /// The part of `pool` that can stand without the suspects.
    fn early(&self, pool: &Set, placed: &Set) -> Set {
        let suspects: Set = self
            .input
            .suspects
            .iter()
            .copied()
            .filter(|m| pool.contains(m))
            .collect();
        let whole: Set = pool.union(placed).copied().collect();
        self.without(&whole, &suspects)
            .intersection(pool)
            .copied()
            .collect()
    }

    /// `pool` as units, each with everything it needs in `placed` or in an
    /// earlier unit. A unit is one mod, or mods that need each other and can
    /// only arrive together. Suspects, and what needs them, come last.
    fn arrange(&self, pool: &Set, placed: &Set) -> Vec<Vec<usize>> {
        let early = self.early(pool, placed);
        let late: Set = pool.difference(&early).copied().collect();
        let mut placed = placed.clone();
        let mut units = Vec::new();
        for mut left in [early, late] {
            while !left.is_empty() {
                let free = left
                    .iter()
                    .copied()
                    .filter(|&m| self.satisfied(m, &placed))
                    .min_by_key(|&m| self.rank(m));
                let unit: Set = match free {
                    Some(m) => Set::from([m]),
                    // Only cycles are left: the smallest set that can stand.
                    None => match self.smallest_closed(&left, &placed) {
                        Some(unit) => unit,
                        None => break,
                    },
                };
                for m in &unit {
                    left.remove(m);
                    placed.insert(*m);
                }
                units.push(unit.into_iter().collect());
            }
        }
        units
    }

    fn smallest_closed(&self, left: &Set, placed: &Set) -> Option<Set> {
        let whole: Set = left.union(placed).copied().collect();
        left.iter()
            .map(|&m| {
                let mut core = placed.clone();
                core.insert(m);
                let closed = self.with_needs(&core, &whole);
                let unit: Set = closed.difference(placed).copied().collect();
                (unit.len(), self.rank(m), unit)
            })
            .min_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)))
            .map(|(_, _, unit)| unit)
    }

    fn rank(&self, m: usize) -> (bool, usize) {
        (!self.input.first.contains(&m), m)
    }

    fn satisfied(&self, m: usize, on: &Set) -> bool {
        self.input.requires[m]
            .iter()
            .all(|alts| alts.iter().any(|a| on.contains(a)))
    }

    /// `set` without `out` and without everything that then lacks something.
    fn without(&self, set: &Set, out: &Set) -> Set {
        let mut on: Set = set.difference(out).copied().collect();
        loop {
            let broken: Vec<usize> = on
                .iter()
                .copied()
                .filter(|&m| !self.satisfied(m, &on))
                .collect();
            if broken.is_empty() {
                return on;
            }
            for m in broken {
                on.remove(&m);
            }
        }
    }

    /// `core` and what it needs, taken from `pool`.
    fn with_needs(&self, core: &Set, pool: &Set) -> Set {
        let mut on = core.clone();
        let mut queue: Vec<usize> = core.iter().copied().collect();
        while let Some(m) = queue.pop() {
            for alts in &self.input.requires[m] {
                if alts.iter().any(|a| on.contains(a)) {
                    continue;
                }
                if let Some(&a) = alts.iter().find(|a| pool.contains(a)) {
                    on.insert(a);
                    queue.push(a);
                }
            }
        }
        on
    }

    fn any_good(&self) -> bool {
        self.facts
            .iter()
            .any(|f| self.known(&f.on) == Some(Verdict::Good))
    }

    /// The newest answer for exactly `on`.
    fn known(&self, on: &Set) -> Option<Verdict> {
        self.facts
            .iter()
            .rev()
            .find(|f| f.on == *on)
            .map(|f| f.verdict)
    }

    /// A second answer for `on`, once. A different one changes the whole run:
    /// it is read from the facts again from the start.
    fn ask_again(&self, on: &Set, left: usize) -> Ask<()> {
        if self.facts.iter().filter(|f| f.on == *on).count() > 1 {
            return Ok(());
        }
        Err(Box::new(Launch {
            on: on.clone(),
            kind: StepKind::Recheck,
            left,
            suspicion: on.clone(),
        }))
    }

    /// The answer for exactly `on`, or the launch that gets it.
    fn ask(&self, on: &Set, kind: StepKind, left: usize, suspicion: &Set) -> Ask<Verdict> {
        match self.known(on) {
            Some(verdict) => Ok(verdict),
            None => Err(Box::new(Launch {
                on: on.clone(),
                kind,
                left,
                suspicion: suspicion.clone(),
            })),
        }
    }
}

/// The middle of the largest untested gap in `lo..hi`; of equal gaps the upper
/// one, where more mods are on and fewer undeclared needs go unmet.
fn next_cut(lo: usize, hi: usize, skipped: &BTreeSet<usize>) -> Option<usize> {
    let mut edges = vec![lo];
    edges.extend(skipped.range(lo + 1..hi));
    edges.push(hi);
    edges
        .windows(2)
        .filter(|w| w[1] - w[0] > 1)
        .max_by_key(|w| w[1] - w[0])
        .map(|w| (w[0] + w[1]).div_ceil(2))
        .filter(|cut| *cut < hi)
}

fn ceil_log2(n: usize) -> usize {
    n.max(1).next_power_of_two().trailing_zeros() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(mods: &[usize]) -> Set {
        mods.iter().copied().collect()
    }

    /// `n` mods that need nothing.
    fn free(n: usize) -> SearchInput {
        SearchInput {
            requires: vec![Vec::new(); n],
            ..SearchInput::default()
        }
    }

    struct Ran {
        end: End,
        launches: Vec<Launch>,
        facts: Vec<Fact>,
    }

    /// Answers every launch from `oracle` until the search ends.
    fn play_from(
        input: &SearchInput,
        mut facts: Vec<Fact>,
        partner: bool,
        oracle: impl Fn(usize, &Launch) -> Verdict,
    ) -> Ran {
        let mut launches = Vec::new();
        loop {
            match next(input, &facts, partner) {
                Step::End(end) => {
                    return Ran {
                        end,
                        launches,
                        facts,
                    }
                }
                Step::Launch(l) => {
                    let before = facts.iter().filter(|f| f.on == l.on).count();
                    let allowed = usize::from(l.kind == StepKind::Recheck);
                    assert_eq!(before, allowed, "launched again: {:?}", l.on);
                    assert!(launches.len() < 2 * input.requires.len() + 40, "no end");
                    let verdict = oracle(launches.len(), &l);
                    facts.push(Fact {
                        on: l.on.clone(),
                        verdict,
                    });
                    launches.push(l);
                }
            }
        }
    }

    fn play(input: &SearchInput, oracle: impl Fn(&Set) -> Verdict) -> Ran {
        play_from(input, Vec::new(), false, |_, l| oracle(&l.on))
    }

    fn with_partner(input: &SearchInput, oracle: impl Fn(&Set) -> Verdict) -> Ran {
        let first = play(input, &oracle);
        play_from(input, first.facts, true, |_, l| oracle(&l.on))
    }

    /// Bad as soon as every mod of one of `causes` is on.
    fn breaks(causes: &[&[usize]], on: &Set) -> Verdict {
        if causes.iter().any(|c| c.iter().all(|m| on.contains(m))) {
            Verdict::Bad
        } else {
            Verdict::Good
        }
    }

    fn found(end: &End) -> &Found {
        match end {
            End::Found(f) => f,
            other => panic!("not found: {other:?}"),
        }
    }

    fn named(f: &Found) -> Vec<Set> {
        let mut all: Vec<Set> = f.culprits.iter().map(|c| c.mods.clone()).collect();
        all.sort();
        all
    }

    #[test]
    fn one_cause_is_named_wherever_it_sits() {
        let input = free(96);
        for m in 0..96 {
            let r = play(&input, |on| breaks(&[&[m]], on));
            let f = found(&r.end);
            assert_eq!(named(f), vec![set(&[m])]);
            assert_eq!(f.cure, Cure::Confirmed);
            assert!(!f.culprits[0].group);
            assert!(r.launches.len() <= 10, "{m}: {}", r.launches.len());
            // What the user reads first as "about N".
            assert!(r.launches[0].left.abs_diff(r.launches.len()) <= 2);
        }
    }

    #[test]
    fn the_estimate_counts_down() {
        let r = play(&free(64), |on| breaks(&[&[40]], on));
        let left: Vec<usize> = r.launches.iter().map(|l| l.left).collect();
        assert!(left.windows(2).all(|w| w[1] < w[0]), "{left:?}");
        assert_eq!(left.last(), Some(&1));
    }

    #[test]
    fn suspicion_shrinks_to_the_cause() {
        let r = play(&free(32), |on| breaks(&[&[5]], on));
        assert_eq!(r.launches[0].suspicion.len(), 32);
        assert!(r.launches.iter().all(|l| l.suspicion.contains(&5)));
        assert_eq!(r.launches.last().unwrap().suspicion, set(&[5]));
    }

    #[test]
    fn a_right_suspect_saves_launches_and_a_wrong_one_costs_at_most_one() {
        let mut input = free(96);
        input.suspects = vec![10, 50, 90];
        let right = play(&input, |on| breaks(&[&[50]], on));
        assert_eq!(named(found(&right.end)), vec![set(&[50])]);
        assert!(right.launches.len() <= 6, "{}", right.launches.len());

        for m in [0, 30, 60, 95] {
            let wrong = play(&input, |on| breaks(&[&[m]], on));
            assert_eq!(named(found(&wrong.end)), vec![set(&[m])]);
            assert!(wrong.launches.len() <= 11, "{}", wrong.launches.len());
        }
    }

    #[test]
    fn suspects_that_are_most_of_the_mods_change_nothing() {
        let mut input = free(8);
        input.suspects = (1..8).collect();
        let r = play(&input, |on| breaks(&[&[3]], on));
        // All, none, then the middle: not the start of the tail.
        assert_eq!(r.launches[2].on.len(), 4);
    }

    #[test]
    fn the_problem_not_showing_ends_at_once() {
        let r = play(&free(20), |_| Verdict::Good);
        assert_eq!(r.end, End::NotReproduced);
        assert_eq!(r.launches.len(), 1);
    }

    #[test]
    fn a_problem_without_mods_is_not_blamed_on_one() {
        let r = play(&free(20), |_| Verdict::Bad);
        assert_eq!(r.end, End::NotMods);
        assert_eq!(r.launches.len(), 2);
        assert!(r.launches[1].on.is_empty());
    }

    #[test]
    fn two_causes_are_both_named() {
        let input = free(40);
        for (a, b) in [(3, 30), (0, 39), (20, 21)] {
            let r = play(&input, |on| breaks(&[&[a], &[b]], on));
            let f = found(&r.end);
            assert_eq!(named(f), vec![set(&[a]), set(&[b])]);
            assert_eq!(f.cure, Cure::Confirmed);
        }
    }

    #[test]
    fn a_conflict_is_cured_by_one_mod_and_the_partner_is_named_when_asked() {
        let input = free(40);
        let oracle = |on: &Set| breaks(&[&[7, 25]], on);
        let first = play(&input, oracle);
        let f = found(&first.end);
        assert_eq!(f.culprits.len(), 1);
        assert_eq!(f.culprits[0].partner, Partner::NotAsked);

        let asked = with_partner(&input, oracle);
        let f = found(&asked.end);
        let Partner::With(partners) = &f.culprits[0].partner else {
            panic!("{f:?}")
        };
        assert_eq!(partners.len(), 1);
        let both: Set = f.culprits[0]
            .mods
            .union(&partners[0].mods)
            .copied()
            .collect();
        assert_eq!(both, set(&[7, 25]));
        assert_eq!(partners[0].enough, Some(true));
    }

    #[test]
    fn a_partner_whose_removal_is_no_cure_says_so() {
        // 30 breaks with 5 and, separately, with 12.
        let oracle = |on: &Set| breaks(&[&[5, 30], &[12, 30]], on);
        let r = with_partner(&free(40), oracle);
        let f = found(&r.end);
        assert_eq!(named(f), vec![set(&[30])]);
        let Partner::With(partners) = &f.culprits[0].partner else {
            panic!("{f:?}")
        };
        assert_eq!(partners[0].enough, Some(false));
    }

    #[test]
    fn a_lone_cause_has_no_partner() {
        let r = with_partner(&free(40), |on| breaks(&[&[9]], on));
        assert_eq!(found(&r.end).culprits[0].partner, Partner::Alone);
    }

    #[test]
    fn a_partner_is_not_named_when_the_cause_alone_told_nothing() {
        // 9 breaks the game alone; the launch with only 9 on is not counted.
        for n in [2, 10, 40] {
            let cause = n - 1;
            let r = with_partner(&free(n), |on| {
                if *on == set(&[cause]) {
                    Verdict::Skip
                } else {
                    breaks(&[&[cause]], on)
                }
            });
            assert_eq!(found(&r.end).culprits[0].partner, Partner::Unknown, "{n}");
        }
    }

    #[test]
    fn a_partner_is_still_named_when_a_good_launch_says_so() {
        // A real conflict: 25 alone is not counted, 25 with others is good.
        let r = with_partner(&free(40), |on| {
            if *on == set(&[25]) {
                Verdict::Skip
            } else {
                breaks(&[&[7, 25]], on)
            }
        });
        let f = found(&r.end);
        assert_eq!(named(f), vec![set(&[25])]);
        let Partner::With(partners) = &f.culprits[0].partner else {
            panic!("{f:?}")
        };
        assert_eq!(partners[0].mods, set(&[7]));
    }

    #[test]
    fn a_conflict_of_three_names_all_three() {
        let r = with_partner(&free(40), |on| breaks(&[&[4, 18, 33]], on));
        let f = found(&r.end);
        let Partner::With(partners) = &f.culprits[0].partner else {
            panic!("{f:?}")
        };
        let mut all = f.culprits[0].mods.clone();
        partners.iter().for_each(|p| all.extend(&p.mods));
        assert_eq!(all, set(&[4, 18, 33]));
    }

    #[test]
    fn conflicts_that_share_a_mod_point_at_it() {
        // 2 is early, so the halving finds 20 and 31.
        let oracle = |on: &Set| breaks(&[&[2, 20], &[2, 31]], on);
        let r = with_partner(&free(40), oracle);
        let f = found(&r.end);
        assert_eq!(named(f), vec![set(&[20]), set(&[31])]);
        assert_eq!(f.shared_partner, Some(set(&[2])));
        assert_eq!(
            oracle(&(0..40).filter(|m| *m != 2).collect()),
            Verdict::Good
        );
    }

    #[test]
    fn mods_that_need_each_other_are_one_cause() {
        let mut input = free(10);
        input.requires[3] = vec![vec![6]];
        input.requires[6] = vec![vec![3]];
        let r = play(&input, |on| breaks(&[&[6]], on));
        let f = found(&r.end);
        assert_eq!(named(f), vec![set(&[3, 6])]);
        assert!(!f.culprits[0].group);
    }

    #[test]
    fn a_mod_is_never_launched_without_what_it_needs() {
        let mut input = free(6);
        // 0 needs 4 or 5; 1 needs 0.
        input.requires[0] = vec![vec![4, 5]];
        input.requires[1] = vec![vec![0]];
        for m in 0..6 {
            let r = play(&input, |on| breaks(&[&[m]], on));
            for l in &r.launches {
                assert!(closed(&input, &l.on), "{:?}", l.on);
            }
            assert_eq!(named(found(&r.end)), vec![set(&[m])], "{m}");
        }
    }

    #[test]
    fn libraries_needed_without_a_word_come_first() {
        let mut input = free(8);
        input.first = vec![6];
        let r = play(&input, |on| breaks(&[&[1]], on));
        for l in r.launches.iter().filter(|l| l.kind == StepKind::Halve) {
            assert!(l.on.contains(&6));
        }
    }

    #[test]
    fn one_wrong_answer_while_halving_is_repaired_and_no_innocent_mod_stays() {
        let input = free(48);
        for m in [0, 11, 24, 47] {
            let honest = play(&input, |on| breaks(&[&[m]], on));
            for (i, l) in honest.launches.iter().enumerate() {
                if l.kind != StepKind::Halve {
                    continue;
                }
                let r = play_from(&input, Vec::new(), false, |k, l| {
                    match breaks(&[&[m]], &l.on) {
                        Verdict::Bad if k == i => Verdict::Good,
                        Verdict::Good if k == i => Verdict::Bad,
                        v => v,
                    }
                });
                let f = found(&r.end);
                assert_eq!(named(f), vec![set(&[m])], "mod {m}, answer {i}");
                assert_eq!(f.cure, Cure::Confirmed);
            }
        }
    }

    #[test]
    fn launches_that_tell_nothing_give_a_group_that_holds_the_cause() {
        // A prefix that holds 20..=27 but not 28 fails in its own way.
        let input = free(40);
        let r = play(&input, |on| {
            if on.contains(&20) && !on.contains(&28) {
                Verdict::Skip
            } else {
                breaks(&[&[24]], on)
            }
        });
        let f = found(&r.end);
        assert!(f.culprits[0].group);
        assert!(f.culprits[0].mods.contains(&24));
        assert!(f.culprits[0].mods.len() <= 9, "{:?}", f.culprits[0].mods);
        assert_eq!(f.cure, Cure::Confirmed);
    }

    #[test]
    fn a_cure_that_tells_nothing_is_not_called_confirmed() {
        let input = free(16);
        let r = play(&input, |on| {
            if on.len() == 15 {
                Verdict::Skip
            } else {
                breaks(&[&[5]], on)
            }
        });
        let f = found(&r.end);
        assert_eq!(named(f), vec![set(&[5])]);
        assert_eq!(f.cure, Cure::Unchecked);
    }

    #[test]
    fn without_a_single_good_launch_no_mod_is_named() {
        let r = play(&free(30), |on| {
            if on.is_empty() {
                Verdict::Skip
            } else {
                Verdict::Bad
            }
        });
        assert_eq!(r.end, End::CouldNotTell);
    }

    #[test]
    fn an_empty_launch_that_told_nothing_does_not_hide_the_first_mod() {
        let r = play(&free(30), |on| {
            if on.is_empty() {
                Verdict::Skip
            } else {
                breaks(&[&[0]], on)
            }
        });
        assert_eq!(named(found(&r.end)), vec![set(&[0])]);
    }

    #[test]
    fn more_causes_than_the_limit_say_it_is_still_there() {
        let causes: Vec<Vec<usize>> = (0..8).map(|m| vec![m * 3]).collect();
        let refs: Vec<&[usize]> = causes.iter().map(Vec::as_slice).collect();
        let r = play(&free(30), |on| breaks(&refs, on));
        let f = found(&r.end);
        assert_eq!(f.cure, Cure::StillThere);
        assert_eq!(f.culprits.len(), MAX_CULPRITS);
    }

    #[test]
    fn a_taken_back_answer_returns_to_the_same_launch() {
        let input = free(50);
        let r = with_partner(&input, |on| breaks(&[&[8, 31]], on));
        let plain = play(&input, |on| breaks(&[&[8, 31]], on));
        for k in 0..plain.launches.len() {
            assert_eq!(
                next(&input, &plain.facts[..k], false),
                Step::Launch(plain.launches[k].clone())
            );
        }
        assert!(r.facts.len() > plain.facts.len());
    }

    fn closed(input: &SearchInput, on: &Set) -> bool {
        on.iter().all(|&m| {
            input.requires[m]
                .iter()
                .all(|alts| alts.iter().any(|a| on.contains(a)))
        })
    }

    /// xorshift: the same graphs on every run.
    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    fn random_input(rng: &mut Rng) -> SearchInput {
        let n = 2 + rng.below(40);
        let mut input = free(n);
        for m in 0..n {
            for _ in 0..rng.below(3) {
                let alts: Vec<usize> = (0..1 + rng.below(2))
                    .map(|_| rng.below(n))
                    .filter(|a| *a != m)
                    .collect();
                if !alts.is_empty() {
                    input.requires[m].push(alts);
                }
            }
        }
        for _ in 0..rng.below(4) {
            input.suspects.push(rng.below(n));
        }
        if rng.below(2) == 0 {
            input.first.push(rng.below(n));
        }
        input
    }

    #[test]
    fn generated_sets_find_what_was_planted() {
        for seed in 1..=120u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let input = random_input(&mut rng);
            let n = input.requires.len();
            let mut causes: Vec<Vec<usize>> = Vec::new();
            for _ in 0..1 + rng.below(2) {
                causes.push((0..1 + rng.below(3)).map(|_| rng.below(n)).collect());
            }
            let refs: Vec<&[usize]> = causes.iter().map(Vec::as_slice).collect();
            let oracle = |on: &Set| breaks(&refs, on);
            let r = with_partner(&input, oracle);
            for f in &r.facts {
                assert!(closed(&input, &f.on), "seed {seed}: {:?}", f.on);
            }
            let f = found(&r.end);
            assert_eq!(f.cure, Cure::Confirmed, "seed {seed}");
            // Turning the named mods off, with what needs them, is a cure…
            let named: Set = f.culprits.iter().flat_map(|c| c.mods.clone()).collect();
            let search = Search {
                input: &input,
                facts: &[],
            };
            let all: Set = (0..n).collect();
            assert_eq!(
                oracle(&search.without(&all, &named)),
                Verdict::Good,
                "seed {seed}"
            );
            // …and none of them can stay.
            for c in &f.culprits {
                let others: Set = f
                    .culprits
                    .iter()
                    .filter(|o| *o != c)
                    .flat_map(|o| o.mods.clone())
                    .collect();
                assert_eq!(
                    oracle(&search.without(&all, &others)),
                    Verdict::Bad,
                    "seed {seed}"
                );
                if let Partner::With(ps) = &c.partner {
                    for p in ps.iter().filter(|p| f.culprits.len() == 1 && !p.group) {
                        let good = oracle(&search.without(&all, &p.mods)) == Verdict::Good;
                        assert_eq!(p.enough, Some(good), "seed {seed}");
                    }
                }
            }
            if let Some(hub) = &f.shared_partner {
                assert_eq!(
                    oracle(&search.without(&all, hub)),
                    Verdict::Good,
                    "seed {seed}"
                );
            }
        }
    }

    #[test]
    fn generated_sets_with_launches_that_tell_nothing_end_and_stay_honest() {
        for seed in 1..=120u64 {
            let mut rng = Rng(seed.wrapping_mul(0xD134_2543_DE82_EF95) | 1);
            let input = random_input(&mut rng);
            let n = input.requires.len();
            let cause = [rng.below(n)];
            let salt = rng.below(1000);
            let oracle = |on: &Set| {
                let h = on
                    .iter()
                    .fold(salt, |h, m| h.wrapping_mul(31).wrapping_add(m + 1));
                if on.len() != n && h.is_multiple_of(3) {
                    Verdict::Skip
                } else {
                    breaks(&[&cause], on)
                }
            };
            let r = with_partner(&input, oracle);
            match &r.end {
                End::CouldNotTell => {
                    assert!(
                        r.facts.iter().all(|f| f.verdict != Verdict::Good),
                        "seed {seed}"
                    )
                }
                end => {
                    let all: Set = found(end)
                        .culprits
                        .iter()
                        .flat_map(|c| c.mods.clone())
                        .collect();
                    assert!(all.contains(&cause[0]), "seed {seed}: {end:?}");
                    // It breaks the game alone: nothing may be said to belong to it.
                    assert!(
                        found(end)
                            .culprits
                            .iter()
                            .all(|c| !matches!(c.partner, Partner::With(_))),
                        "seed {seed}: {end:?}"
                    );
                }
            }
        }
    }
}
