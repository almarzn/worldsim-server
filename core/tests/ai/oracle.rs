//! The rules of `docs/architecture.md`, "How the AI talks to a universe", written a second time
//! without looking at the code, and compared with it on random trees at every tick.

use std::collections::{BTreeMap, BTreeSet};

use crate::common::{Random, inside};
use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Condition, Consideration, Curve, EventId, FactId, Facts, Input, Pick, Run, Score, StateDef,
    Status, TaskId, Tasks, TreeBuilder, Utility, Vocabulary,
};

const TREES: u64 = 5_000;
const TICKS: u64 = 80;
const FACTS: [&str; 4] = ["f0", "f1", "f2", "f3"];
const EVENTS: [&str; 3] = ["e0", "e1", "e2"];

#[derive(Clone, Copy)]
struct Limit {
    fact: usize,
    at_least: bool,
    value: f32,
}

#[derive(Clone, Default)]
struct Node {
    parent: Option<usize>,
    children: Vec<usize>,
    takes_first: bool,
    bonus: f32,
    limits: Vec<Limit>,
    weight: f32,
    scored_by: Option<usize>,
    tasks: usize,
    on_done: Vec<usize>,
    on_failed: Vec<usize>,
    on_event: Vec<(usize, usize)>,
    on_when: Vec<(Vec<Limit>, usize)>,
    retry_after: u64,
}

/// The n-th condition that leads somewhere, among those written on a state.
type Clause = (usize, usize);

/// Something that the character is in the middle of. It started with an event, with a condition, or
/// with the end of a state that scores chose, and lasts until its whole sequence is done.
#[derive(Clone)]
struct Affair {
    reason: Option<Clause>,
    /// Everything between these two belongs to it: the state it comes from, which does not, and the
    /// state where it is now, which does.
    from: usize,
    at: usize,
    /// The first state that it brought the character into. When it is over, the AI has to choose
    /// again from there down to `at`.
    first: Option<usize>,
    /// The states of the sequence so far.
    seen: BTreeSet<usize>,
}

/// What a character is in the middle of.
#[derive(Clone, Default)]
struct Situation {
    /// The active states, from the root down.
    path: Vec<usize>,
    affairs: Vec<Affair>,
    /// The states that finished, and whether they succeeded.
    finished: BTreeMap<usize, bool>,
    /// The conditions that started, and when they were last true.
    clauses: BTreeMap<Clause, u64>,
    /// Those that got all they wanted.
    satisfied: BTreeSet<Clause>,
    /// The states that failed, and the tick when scores can take them again.
    failed: BTreeMap<usize, u64>,
}

impl Situation {
    fn active(&self) -> &[usize] {
        if self.path.is_empty() {
            &[0]
        } else {
            &self.path
        }
    }

    fn depth(&self, state: usize) -> Option<usize> {
        self.active().iter().position(|&s| s == state)
    }

    fn satisfy(&mut self, affair: &Affair) {
        self.satisfied.extend(affair.reason);
    }
}

/// What the end of a state brings.
struct Outcome {
    state: usize,
    /// It succeeded, or the author said what to do after the failure.
    success: bool,
    leads: Option<usize>,
    /// The affairs that go on where it leads, or that are over if it leads nowhere.
    concerned: Vec<usize>,
}

/// A condition that leads the character elsewhere.
struct Call {
    clause: Clause,
    keep: usize,
}

/// A condition stops once it has not been true for this long.
const STOPS_AFTER: u64 = 20;

struct Rules<'a> {
    nodes: &'a [Node],
    facts: &'a [f32; 4],
    failed: BTreeSet<usize>,
}

impl Rules<'_> {
    fn all_hold(&self, limits: &[Limit]) -> bool {
        limits.iter().all(|limit| self.holds(limit))
    }

    fn holds(&self, limit: &Limit) -> bool {
        let value = self.facts[limit.fact];
        if limit.at_least {
            value >= limit.value
        } else {
            value <= limit.value
        }
    }

    fn score(&self, state: usize) -> f32 {
        let node = &self.nodes[state];
        node.weight * node.scored_by.map_or(1.0, |f| self.facts[f])
    }

    fn open(&self, state: usize) -> bool {
        let node = &self.nodes[state];
        let compared = node.parent.is_some_and(|p| !self.nodes[p].takes_first);
        self.all_hold(&node.limits)
            && (!compared || self.score(state) > 0.0)
            && (node.children.is_empty() || node.children.iter().any(|&child| self.open(child)))
    }

    /// Scores skip a state that failed, and a group that would only try such a state again.
    fn skipped(&self, state: usize) -> bool {
        self.failed.contains(&state) || self.choose(state).is_some_and(|child| self.skipped(child))
    }

    fn choose(&self, group: usize) -> Option<usize> {
        let node = &self.nodes[group];
        let mut open: Vec<_> = node.children.clone();
        open.retain(|&child| self.open(child));
        if !open.iter().all(|&child| self.skipped(child)) {
            open.retain(|&child| !self.skipped(child));
        }
        let better = |best, child| {
            if node.takes_first || self.score(child) <= self.score(best) {
                best
            } else {
                child
            }
        };
        open.into_iter().reduce(better)
    }

    fn down(&self, mut path: Vec<usize>) -> Vec<usize> {
        while let Some(child) = self.choose(path.last().copied().unwrap()) {
            path.push(child);
        }
        path
    }

    fn way(&self, state: usize) -> Vec<usize> {
        let mut way = vec![state];
        while let Some(parent) = self.nodes[way[0]].parent {
            way.insert(0, parent);
        }
        way
    }

    fn reachable(&self, state: usize) -> bool {
        self.way(state).iter().all(|&s| self.open(s))
    }

    fn end_leads(&self, path: &[usize], state: usize, success: bool) -> Option<usize> {
        let depth = path.iter().position(|&s| s == state).unwrap();
        let around = path[..=depth].iter().rev().map(|&s| &self.nodes[s]);
        let mut targets = around.flat_map(|node| {
            if success {
                &node.on_done
            } else {
                &node.on_failed
            }
        });
        targets.find(|&&target| self.reachable(target)).copied()
    }

    fn target(&self, clause: Clause) -> usize {
        self.nodes[clause.0].on_when[clause.1].1
    }

    fn is_true(&self, clause: Clause) -> bool {
        self.all_hold(&self.nodes[clause.0].on_when[clause.1].0)
    }

    fn clauses_on(&self, path: &[usize]) -> Vec<Clause> {
        let on = |&state: &usize| (0..self.nodes[state].on_when.len()).map(move |n| (state, n));
        path.iter().flat_map(on).collect()
    }

    /// Adds the conditions on these states that start now, and returns them.
    fn start(&self, now: &mut Situation, states: &[usize], tick: u64) -> Vec<Clause> {
        let mut new = self.clauses_on(states);
        new.retain(|clause| {
            !now.clauses.contains_key(clause)
                && self.is_true(*clause)
                && self.reachable(self.target(*clause))
        });
        now.clauses.extend(new.iter().map(|&clause| (clause, tick)));
        new
    }

    /// Whether a state belongs to an affair, so that scores leave it alone.
    fn belongs(&self, state: usize, affair: &Affair) -> bool {
        let way = self.way(affair.at);
        let mut inside = way.iter().skip_while(|&&s| s != affair.from).skip(1);
        inside.any(|&s| s == state)
    }

    /// The states that the AI has to choose again once an affair is over.
    fn to_choose(&self, affair: &Affair) -> Vec<usize> {
        let way = self.way(affair.at);
        let from = way.iter().skip_while(|&&s| Some(s) != affair.first);
        from.copied().collect()
    }

    /// The one nearest to the root.
    fn highest(&self, states: impl IntoIterator<Item = usize>) -> Option<usize> {
        states
            .into_iter()
            .min_by_key(|&state| self.way(state).len())
    }

    /// Whether the end of a state waits for an affair inside it, which comes from further up. The
    /// root has nothing further up, so it waits for all.
    fn waits_for(&self, state: usize, affair: &Affair) -> bool {
        affair.at != state && (state == 0 || self.belongs(state, affair))
    }

    /// The first state from the root whose end counts. A state around an affair that comes from
    /// further up waits.
    fn ended(&self, now: &Situation) -> Option<usize> {
        let waits = |state: usize| {
            let mut affairs = now.affairs.iter();
            affairs.any(|affair| self.waits_for(state, affair))
        };
        let mut path = now.path.iter().copied();
        path.find(|&state| now.finished.contains_key(&state) && !waits(state))
    }

    fn outcome(&self, now: &Situation) -> Option<Outcome> {
        let state = self.ended(now)?;
        let success = now.finished[&state];
        let depth = now.depth(state).unwrap();
        let all = || now.affairs.iter().enumerate();
        let mut leads = self.end_leads(&now.path, state, success);
        let mut concerned = BTreeSet::new();
        for (index, affair) in all() {
            let at = now.depth(affair.at).unwrap();
            let goes_too = leads.is_some_and(|target| {
                let stays = &now.path[..self.kept(now, target, state)];
                let starts_over =
                    now.path.contains(&target) && self.way(affair.at).contains(&target);
                at < depth && (!stays.contains(&affair.at) || starts_over)
            });
            if affair.at == state || goes_too {
                concerned.insert(index);
            }
        }
        // Without a condition, nothing goes round for ever. Those that meet are one, so one that
        // comes back is enough.
        let plain = |index: &usize| {
            let affair = &now.affairs[*index];
            affair.reason.is_none()
                || leads.is_some_and(|target| self.gets_out(now, affair, target, state))
        };
        let back = |index: &usize| {
            let affair = &now.affairs[*index];
            leads.is_some_and(|target| {
                target == state || affair.reason.is_none() && affair.seen.contains(&target)
            })
        };
        let is_back = concerned.iter().any(|index| plain(index) && back(index));
        let at_once = concerned.is_empty() && leads == Some(state);
        if at_once || is_back && concerned.iter().all(plain) {
            leads = None;
        }
        if leads.is_none() {
            // A group without a task never finishes by itself. What it was doing is what an affair
            // brought the character into, or the state that finished.
            let mut before = None;
            while before != Some(concerned.len()) {
                before = Some(concerned.len());
                let tops = concerned
                    .iter()
                    .filter_map(|&index: &usize| now.affairs[index].first)
                    .filter_map(|first| now.depth(first));
                let tops: Vec<_> = tops.chain([depth]).collect();
                for (index, affair) in all() {
                    let at = now.depth(affair.at).unwrap();
                    let nothing_runs = |&top: &usize| {
                        let mut around = now.path[at..top.max(at + 1)].iter();
                        around.all(|&s| self.nodes[s].tasks == 0)
                    };
                    if affair.reason.is_none() && at < depth && tops.iter().any(nothing_runs) {
                        concerned.insert(index);
                    }
                }
            }
        }
        Some(Outcome {
            state,
            success: success || self.end_leads(&now.path, state, success).is_some(),
            leads,
            concerned: concerned.into_iter().collect(),
        })
    }

    /// A condition counts inside the state that it is written on, as long as that state goes on.
    /// Whether the end of `ends` takes the affair of a condition out of there.
    fn gets_out(&self, now: &Situation, affair: &Affair, target: usize, ends: usize) -> bool {
        let goes_on = &now.path[..self.kept(now, target, ends)];
        affair.reason.is_some_and(|(on, _)| {
            target == on || !self.way(target).contains(&on) || !goes_on.contains(&on)
        })
    }

    /// How many of the first states go on when the end of a state leads to `target`.
    fn kept(&self, now: &Situation, target: usize, ends: usize) -> usize {
        let path = self.down(self.way(target));
        let common = now.path.iter().zip(&path).take_while(|(a, b)| a == b);
        common.count().min(now.depth(ends).unwrap())
    }

    /// The deepest of the states that go on, among those around `state` and itself.
    fn around(&self, now: &Situation, state: usize, keep: usize) -> usize {
        let way = self.way(state);
        let stays = &now.active()[..keep.max(1)];
        way.into_iter().rfind(|s| stays.contains(s)).unwrap()
    }

    fn move_to(&self, now: &mut Situation, path: Vec<usize>, keep: usize, tick: u64) -> usize {
        now.failed.retain(|s, _| !path.contains(s));
        self.start(now, &path[keep.max(1)..], tick);
        now.path = path;
        keep
    }

    /// An event or a condition on the state `from` leads to `target`.
    fn jump(
        &self,
        now: &mut Situation,
        (reason, from): (Option<Clause>, usize),
        target: usize,
        keep: usize,
        mut choose_again: BTreeSet<usize>,
        tick: u64,
    ) -> usize {
        let outcome = self.outcome(now);
        for (index, affair) in std::mem::take(&mut now.affairs).into_iter().enumerate() {
            if let Some(outcome) = &outcome
                && outcome.success
                && outcome.leads.is_none()
                && outcome.concerned.contains(&index)
            {
                now.satisfy(&affair);
            }
            let again = reason.is_some() && affair.reason == reason;
            if now.active()[..keep].contains(&affair.at) && !again {
                now.affairs.push(affair);
            } else {
                choose_again.extend(self.to_choose(&affair));
            }
        }
        let way = self.way(target);
        // The new affair stands for those that it cuts: what they had left to choose waits for it.
        choose_again.retain(|state| now.active()[..keep].contains(state));
        choose_again.extend(way[keep.max(1)..].iter().copied());
        if target != 0 {
            now.affairs.push(Affair {
                reason,
                from: self.around(now, from, keep),
                at: target,
                first: self.highest(choose_again),
                seen: BTreeSet::from([target]),
            });
        }
        self.move_to(now, self.down(way), keep, tick)
    }

    /// The end of a state leads to `target`.
    fn follow(
        &self,
        now: &mut Situation,
        outcome: &Outcome,
        target: usize,
        mut choose_again: BTreeSet<usize>,
        tick: u64,
    ) -> usize {
        let keep = self.kept(now, target, outcome.state);
        let way = self.way(target);
        let mut going = Vec::new();
        for (index, affair) in std::mem::take(&mut now.affairs).into_iter().enumerate() {
            if outcome.concerned.contains(&index) {
                going.push(affair);
            } else if now.path[..keep].contains(&affair.at) {
                now.affairs.push(affair);
            } else {
                choose_again.extend(self.to_choose(&affair));
            }
        }
        if target == 0 {
            for affair in going {
                now.satisfy(&affair);
            }
        } else {
            if going.is_empty() {
                going.push(Affair {
                    reason: None,
                    from: outcome.state,
                    at: outcome.state,
                    first: None,
                    seen: BTreeSet::from([outcome.state]),
                });
            }
            for affair in &mut going {
                if self.gets_out(now, affair, target, outcome.state) {
                    now.satisfy(affair);
                    affair.reason = None;
                    affair.seen = BTreeSet::from([outcome.state]);
                }
            }
            if going
                .iter()
                .any(|affair| affair.reason.is_none() && affair.seen.contains(&target))
            {
                let plain = going.iter().filter(|affair| affair.reason.is_none());
                choose_again.extend(plain.flat_map(|affair| self.to_choose(affair)));
                going.retain(|affair| affair.reason.is_some());
            }
            choose_again.retain(|state| now.path[..keep].contains(state));
            choose_again.extend(way.iter().skip(keep.max(1)));
            choose_again.retain(|state| way.contains(state));
            let group = self.nodes[target].parent.unwrap();
            for affair in &mut going {
                let from = self.around(now, affair.from, keep);
                // Its target can also be around the state it came from.
                affair.from = if self.way(group).contains(&from) {
                    from
                } else {
                    group
                };
                affair.at = target;
                let own = affair.first.filter(|&s| now.path[..keep].contains(&s));
                let own = own.filter(|s| way.contains(s));
                affair.first = self.highest(choose_again.iter().copied().chain(own));
                affair.seen.insert(target);
            }
            // Those without a condition are one from here on.
            let (mut going, plain): (Vec<_>, Vec<_>) = going
                .into_iter()
                .partition(|affair| affair.reason.is_some());
            going.extend(plain.into_iter().reduce(|mut one, other| {
                if self.way(one.from).contains(&other.from) {
                    one.from = other.from;
                }
                one.first = self.highest(one.first.into_iter().chain(other.first));
                one.seen.extend(other.seen);
                one
            }));
            now.affairs.extend(going);
        }
        self.move_to(now, self.down(way), keep, tick)
    }

    /// Leaves aside the states that failed.
    fn fail(&mut self, now: &mut Situation, tick: u64) {
        now.failed.retain(|_, until| tick < *until);
        let path = now.path.clone();
        for state in path {
            let mut affairs = now.affairs.iter();
            if now.finished.get(&state) != Some(&false)
                || affairs.any(|affair| self.waits_for(state, affair))
                || self.end_leads(&now.path, state, false).is_some()
            {
                continue;
            }
            let until = tick + self.nodes[state].retry_after;
            now.failed.insert(state, until);
            // The sequence of a condition failed: it starts again from its first state, but later.
            for affair in now.affairs.iter().filter(|affair| affair.at == state) {
                let first = affair.reason.map(|clause| self.target(clause));
                now.failed.extend(first.map(|first| (first, until)));
            }
        }
        self.failed = now.failed.keys().copied().collect();
    }

    /// Forgets the conditions that stopped, and what they started. Returns the states that these
    /// had entered.
    fn stop(&self, now: &mut Situation, tick: u64) -> BTreeSet<usize> {
        now.clauses.retain(|_, last| tick - *last <= STOPS_AFTER);
        let Situation {
            clauses,
            satisfied,
            affairs,
            ..
        } = now;
        satisfied.retain(|clause| clauses.contains_key(clause));
        let mut choose_again = BTreeSet::new();
        affairs.retain(|affair| {
            let goes_on = affair.reason.is_none_or(|c| clauses.contains_key(&c));
            if !goes_on {
                choose_again.extend(self.to_choose(affair));
            }
            goes_on
        });
        for (clause, last) in clauses {
            let has_led = satisfied.contains(clause)
                || affairs.iter().any(|affair| affair.reason == Some(*clause));
            if self.is_true(*clause) && (has_led || self.reachable(self.target(*clause))) {
                *last = tick;
            }
        }
        choose_again
    }

    /// The conditions on the active states that want something they can get, the first to serve
    /// first.
    fn wanting(&self, now: &Situation, affairs: &[Affair]) -> Vec<Clause> {
        let mut clauses = self.clauses_on(now.active());
        clauses.retain(|clause| {
            let target = self.target(*clause);
            now.clauses.contains_key(clause)
                && !now.satisfied.contains(clause)
                && affairs.iter().all(|affair| affair.reason != Some(*clause))
                && self.is_true(*clause)
                && self.reachable(target)
                && !self.skipped(target)
                && !self.way(target).iter().any(|s| self.failed.contains(s))
        });
        clauses
    }

    /// The condition that leads elsewhere. `affairs`: those that go on. `leaves`: the first state
    /// that ends in any case.
    fn call(
        &self,
        now: &Situation,
        new: &[Clause],
        affairs: &[Affair],
        leaves: Option<usize>,
    ) -> Option<Call> {
        let ended = self.ended(now);
        let order = self.clauses_on(now.active());
        let place = |clause: &Clause| order.iter().position(|c| c == clause);
        let mut others_wait: Vec<usize> = Vec::new();
        for clause in self.wanting(now, affairs) {
            let target = self.target(clause);
            // The character never leaves the root, so nothing leads there.
            if target == 0 {
                continue;
            }
            if clause.0 != 0 && leaves.is_some_and(|s| self.way(clause.0).contains(&s)) {
                continue;
            }
            let way = self.way(target);
            let keep = match now.depth(target).filter(|_| !now.path.is_empty()) {
                Some(depth) if ended == Some(target) || self.also_ended(now, target) => depth,
                Some(_) => continue,
                None => now
                    .path
                    .iter()
                    .zip(&way)
                    .take_while(|(a, b)| a == b)
                    .count(),
            };
            let stays = &now.path[..keep];
            let through_an_end = stays.iter().any(|&state| {
                now.finished.contains_key(&state)
                    && state != 0
                    && !self.way(state).split_last().unwrap().1.contains(&clause.0)
                    && !affairs.iter().any(|affair| {
                        stays.contains(&affair.at)
                            && affair.at != state
                            && self.belongs(state, affair)
                    })
            });
            let mut cut = affairs.iter().filter(|a| !stays.contains(&a.at)).peekable();
            let nothing_to_cut = cut.peek().is_none();
            let comes_first = new.contains(&clause)
                && others_wait.iter().all(|&other| other < keep)
                && cut.all(|affair| {
                    let of = affair.reason.as_ref();
                    of.is_none_or(|of| place(of).is_none_or(|of| of > place(&clause).unwrap()))
                });
            if !through_an_end && (nothing_to_cut || comes_first) {
                return Some(Call { clause, keep });
            }
            others_wait.push(keep);
        }
        None
    }

    /// Whether this state finished and its end does not wait.
    fn also_ended(&self, now: &Situation, state: usize) -> bool {
        let mut affairs = now.affairs.iter();
        now.finished.contains_key(&state) && !affairs.any(|affair| self.waits_for(state, affair))
    }

    /// The character is where a transition leads already: it is in the middle of that from now on.
    fn settle_in(&self, now: &mut Situation, reason: Option<Clause>, from: usize, at: usize) {
        if at == 0 {
            return;
        }
        let group = self.nodes[at].parent.unwrap();
        let from = if self.way(group).contains(&from) {
            from
        } else {
            group
        };
        now.affairs.push(Affair {
            reason,
            from,
            at,
            first: None,
            seen: BTreeSet::from([at]),
        });
    }

    /// Plays one step, and returns how many of the first states neither end nor start over.
    fn step(&mut self, now: &mut Situation, events: &[usize], tick: u64) -> usize {
        let choose_again = self.stop(now, tick);
        let event = self.event(now, events);
        self.fail(now, tick);
        if let Some((from, target)) = event {
            let way = self.way(target);
            let keep = now.path.iter().zip(&way).take_while(|(a, b)| a == b);
            let keep = keep.count();
            return self.jump(now, (None, from), target, keep, choose_again, tick);
        }
        let active = now.active().to_vec();
        let new = self.start(now, &active, tick);
        let mut ended = now.path.clone();
        ended.retain(|&state| self.also_ended(now, state));
        for clause in self.wanting(now, &now.affairs) {
            let target = self.target(clause);
            if now.path.contains(&target) && !ended.contains(&target) {
                self.settle_in(now, Some(clause), clause.0, target);
            }
        }

        let outcome = self.outcome(now);
        let mut affairs = now.affairs.clone();
        let mut to_choose = choose_again.clone();
        let mut over_now = BTreeSet::new();
        if let Some(outcome) = outcome.as_ref().filter(|o| o.leads.is_none()) {
            for &index in outcome.concerned.iter().rev() {
                let over = affairs.remove(index);
                // It counts for nothing more, and its condition got what it wanted.
                over_now.extend(self.to_choose(&over));
                if outcome.success {
                    now.satisfy(&over);
                }
            }
        }
        let ends = outcome.as_ref().map(|outcome| outcome.state);
        to_choose.extend(over_now);
        let above = |state: usize| {
            let depth = active.iter().position(|&s| s == state).unwrap();
            active[..depth].to_vec()
        };
        // What ends takes with it all that goes on inside, and what that had left to choose further
        // up is chosen now. So a state further up can be lost in turn.
        let mut lost = None;
        let mut goes = ends.filter(|_| outcome.as_ref().is_some_and(|o| o.leads.is_none()));
        loop {
            if let Some(goes) = goes {
                let (stay, cut): (Vec<_>, Vec<_>) = affairs
                    .into_iter()
                    .partition(|affair| above(goes).contains(&affair.at));
                affairs = stay;
                to_choose.extend(cut.iter().flat_map(|affair| self.to_choose(affair)));
            }
            let next = self.first_lost(now, &affairs, lost.or(ends), &to_choose);
            if next.is_none() {
                break;
            }
            lost = next;
            goes = next;
        }
        // Nor does what is inside a state that ends, wherever that end leads.
        let mut go_on = affairs.clone();
        go_on.retain(|affair| {
            ends.is_none_or(|ends| affair.at == ends || above(ends).contains(&affair.at))
        });
        if let Some(Call { clause, keep }) = self.call(now, &new, &go_on, lost.or(ends)) {
            return self.jump(
                now,
                (Some(clause), clause.0),
                self.target(clause),
                keep,
                choose_again,
                tick,
            );
        }
        if let (None, Some(outcome)) = (lost, &outcome)
            && let Some(target) = outcome.leads
        {
            return self.follow(now, outcome, target, choose_again, tick);
        }
        for affair in &mut affairs {
            let waits = to_choose
                .iter()
                .copied()
                .filter(|&s| self.belongs(s, affair));
            affair.first = self.highest(waits.chain(affair.first));
        }
        now.affairs = affairs;
        let Some(goes) = lost.or(ends) else {
            let path = self.down(now.active().to_vec());
            return self.move_to(now, path, now.path.len(), tick);
        };
        let stays = above(goes);
        now.affairs.retain(|affair| stays.contains(&affair.at));
        let from = if goes == 0 { vec![0] } else { stays.clone() };
        self.move_to(now, self.down(from), stays.len(), tick)
    }

    /// Where an event leads, and the state that handles it.
    fn event(&self, now: &mut Situation, events: &[usize]) -> Option<(usize, usize)> {
        let mut handled = BTreeSet::new();
        for state in now.active().to_vec().into_iter().rev() {
            for &(event, target) in &self.nodes[state].on_event {
                if !events.contains(&event) || handled.contains(&event) || !self.reachable(target) {
                    continue;
                }
                if !now.path.contains(&target) {
                    return Some((state, target));
                }
                handled.insert(event);
                if !now.affairs.iter().any(|a| self.belongs(target, a))
                    && !self.also_ended(now, target)
                {
                    self.settle_in(now, None, state, target);
                }
            }
        }
        None
    }

    /// The first state from the root, above the one that ends, that closes or that a better one
    /// replaces.
    fn first_lost(
        &self,
        now: &Situation,
        affairs: &[Affair],
        ends: Option<usize>,
        choose_again: &BTreeSet<usize>,
    ) -> Option<usize> {
        for (depth, &state) in now.path.iter().enumerate() {
            if Some(state) == ends {
                return None;
            }
            let Some(group) = self.nodes[state].parent else {
                continue;
            };
            let free = !affairs.iter().any(|affair| self.belongs(state, affair));
            let failed_inside = now.path[depth..].iter().any(|s| self.failed.contains(s));
            let gives_way = |best| {
                let nothing_left = failed_inside && self.skipped(state) && !self.skipped(best);
                let beaten = !self.nodes[group].takes_first
                    && self.score(best) > self.score(state) + self.nodes[group].bonus;
                let loses = beaten || choose_again.contains(&state) && best != state;
                nothing_left || free && loses
            };
            if !self.open(state) || self.choose(group).is_some_and(gives_way) {
                return Some(state);
            }
        }
        None
    }
}

fn limit(random: &mut Random) -> Limit {
    Limit {
        fact: random.pick(&[0, 1, 2, 3]),
        at_least: random.chance(50),
        value: random.pick(&[0.0, 0.3, 0.5, 0.7]),
    }
}

fn limits(random: &mut Random) -> Vec<Limit> {
    let count = random.pick(&[1, 1, 2]);
    (0..count).map(|_| limit(random)).collect()
}

fn nodes(random: &mut Random) -> Vec<Node> {
    let count = random.pick(&[2, 4, 7, 12, 20]);
    let mut nodes = vec![Node::default(); count];
    let mut depths = vec![1];
    for state in 1..count {
        let parents: Vec<_> = (0..state).filter(|&s| depths[s] < 8).collect();
        // Often under the last state, so that some trees are deep.
        let last = parents.last().copied().unwrap();
        let any = random.pick(&parents);
        let parent = random.pick(&[last, any]);
        nodes[state].parent = Some(parent);
        nodes[parent].children.push(state);
        depths.push(depths[parent] + 1);
    }
    let all: Vec<_> = (0..count).collect();
    let children: Vec<_> = nodes.iter().map(|node| node.children.clone()).collect();
    let transitions = random.pick(&[10, 30, 60]);
    for (state, node) in nodes.iter_mut().enumerate() {
        node.takes_first = random.chance(40);
        node.bonus = random.pick(&[0.0, 0.2]);
        if state != 0 && random.chance(35) {
            node.limits = limits(random);
        }
        node.weight = random.pick(&[1.0, 1.0, 0.5]);
        if random.chance(75) {
            node.scored_by = Some(random.pick(&[0, 1, 2, 3]));
        }
        node.tasks = random.pick(&[0, 1, 1, 2]);
        node.retry_after = random.pick(&[0, 1, 3, 20]);
        for _ in 0..2 {
            if random.chance(transitions / 2) {
                node.on_done.push(random.pick(&all));
            }
            if random.chance(transitions / 2) {
                node.on_failed.push(random.pick(&all));
            }
            if random.chance(transitions / 2) {
                let event = random.pick(&[0, 1, 2]);
                node.on_event.push((event, random.pick(&all)));
            }
            if random.chance(transitions / 2) {
                let target = random.pick(&inside(&children, state));
                node.on_when.push((limits(random), target));
            }
        }
    }
    nodes
}

fn condition(limit: Limit) -> Condition<&'static str> {
    if limit.at_least {
        Condition::AtLeast(FACTS[limit.fact], limit.value)
    } else {
        Condition::AtMost(FACTS[limit.fact], limit.value)
    }
}

fn describe(nodes: &[Node], state: usize) -> StateDef {
    let node = &nodes[state];
    let children: Vec<_> = node.children.iter().map(|&c| describe(nodes, c)).collect();
    let mut def = if children.is_empty() {
        StateDef::leaf(state.to_string())
    } else {
        let best = Pick::Best {
            keep_bonus: Score::new(node.bonus),
        };
        let pick = if node.takes_first { Pick::First } else { best };
        StateDef::group(state.to_string(), pick, children)
    };
    for task in 0..node.tasks {
        def = def.task(format!("{state}.{task}"));
    }
    for &limit in &node.limits {
        def = def.when(condition(limit));
    }
    let by = |f: usize| Consideration::new(FACTS[f], 0.0, 1.0, Curve::Linear);
    let considerations = node.scored_by.into_iter().map(by).collect();
    def = def.retry_after(node.retry_after);
    def = def.utility(Utility::new(Score::new(node.weight), considerations));
    for target in &node.on_done {
        def = def.on_done(target.to_string());
    }
    for target in &node.on_failed {
        def = def.on_failed(target.to_string());
    }
    for &(event, target) in &node.on_event {
        def = def.on_event(EVENTS[event], target.to_string());
    }
    for (limits, target) in &node.on_when {
        let conditions = limits.iter().copied().map(condition);
        def = def.on_when(conditions, target.to_string());
    }
    def
}

struct Sheet<'a>([FactId; 4], &'a [f32; 4]);

impl Facts for Sheet<'_> {
    fn number(&self, fact: FactId) -> f32 {
        self.1[self.0.iter().position(|f| *f == fact).unwrap()]
    }
}

/// The tasks of one character, and what they did.
#[derive(Default)]
struct World {
    active: Vec<TaskId>,
    ended: BTreeMap<TaskId, Status>,
    log: Vec<String>,
}

struct Universe<'a> {
    names: &'a Vocabulary,
    world: &'a mut World,
    /// What the tasks of each state answer, unless they have already ended.
    answers: &'a [Status],
    resumed: usize,
}

impl Universe<'_> {
    fn did(&mut self, sign: char, task: TaskId) {
        let name = self.names.tasks.name(task).unwrap();
        self.world.log.push(format!("{sign}{name}"));
    }
}

impl Tasks for Universe<'_> {
    fn forget_all(&mut self) {
        assert_eq!(self.world.active, []);
    }

    fn enter(&mut self, task: TaskId) {
        assert!(!self.world.active.contains(&task), "started twice");
        self.world.active.push(task);
        self.did('+', task);
    }

    fn resume(&mut self, task: TaskId) {
        assert_eq!(self.world.active[self.resumed], task);
        self.resumed += 1;
    }

    fn tick(&mut self, task: TaskId) -> Status {
        let name = self.names.tasks.name(task).unwrap();
        let (state, _) = name.split_once('.').unwrap();
        let answer = self.answers[state.parse::<usize>().unwrap()];
        let ended = self.world.ended.get(&task).copied();
        let status = ended.unwrap_or(answer);
        if status != Status::Running {
            self.world.ended.insert(task, status);
        }
        status
    }

    fn exit(&mut self, task: TaskId) {
        assert_eq!(self.world.active.pop(), Some(task), "ended in disorder");
        self.world.ended.remove(&task);
        self.did('-', task);
    }
}

/// What the tasks of a state say together: a failure first, then success once all are done.
fn result(names: &Vocabulary, world: &World, state: usize, tasks: usize) -> Option<bool> {
    let ended = |task: usize| {
        let task = names.tasks.get(&format!("{state}.{task}")).unwrap();
        world.ended.get(&task).copied()
    };
    let all: Vec<_> = (0..tasks).map(ended).collect();
    if all.contains(&Some(Status::Failed)) {
        Some(false)
    } else {
        (tasks > 0 && !all.contains(&None)).then_some(true)
    }
}

fn play(seed: u64) {
    let mut random = Random(seed * 0x9E37_79B9 + 77);
    let nodes = nodes(&mut random);
    let mut names = Vocabulary::default();
    let facts = FACTS.map(|fact| names.facts.declare(fact).unwrap());
    let events = EVENTS.map(|event| names.events.declare(event).unwrap());
    for state in 0..nodes.len() {
        for task in 0..2 {
            names.tasks.declare(format!("{state}.{task}")).unwrap();
        }
    }
    let tree = TreeBuilder::new(&names, describe(&nodes, 0))
        .allow_rings()
        .build()
        .unwrap();

    let mut run = Run::default();
    let mut world = World::default();
    let mut now = Situation::default();
    let mut since = Tick(0);
    let mut values = [0.5; 4];
    let mut quiet = STOPS_AFTER + 1;
    let busy = random.pick(&[5, 25, 60]);
    for tick in 0..TICKS {
        if random.chance(40) {
            let changed = random.pick(&[0, 1, 2, 3]);
            values[changed] = random.pick(&[0.0, 0.2, 0.3, 0.5, 0.6, 0.9, 1.0]);
        }
        let happened: Vec<_> = (0..3).filter(|_| random.chance(15)).collect();
        let answers: Vec<_> = nodes
            .iter()
            .map(|_| match (random.chance(busy), random.chance(70)) {
                (false, _) => Status::Running,
                (true, true) => Status::Done,
                (true, false) => Status::Failed,
            })
            .collect();
        let mut rules = Rules {
            nodes: &nodes,
            facts: &values,
            failed: BTreeSet::new(),
        };
        let before = now.clone();
        let keep = rules.step(&mut now, &happened, tick);

        // A character that is saved and restored must follow the same rules.
        if random.chance(50) {
            run = tree.restore(&tree.save(&run)).unwrap();
        }
        world.log.clear();
        let ids: Vec<EventId> = happened.iter().map(|&event| events[event]).collect();
        let mut universe = Universe {
            names: &names,
            world: &mut world,
            answers: &answers,
            resumed: 0,
        };
        let input = Input {
            now: Tick(tick),
            facts: &Sheet(facts, &values),
            events: &ids,
        };
        tree.step(&mut run, &input, &mut universe);

        let path = run.path().iter().map(|&state| tree.name(state).unwrap());
        let path: Vec<usize> = path.map(|name| name.parse().unwrap()).collect();
        assert_eq!(path, now.path, "tree {seed}, tick {tick}");
        if keep < before.path.len() || path.len() != before.path.len() {
            since = Tick(tick);
        }
        assert_eq!(run.since(), since, "tree {seed}, tick {tick}");
        let tasks = |state: usize| (0..nodes[state].tasks).map(move |t| format!("{state}.{t}"));
        let ended = before.path.iter().skip(keep).copied();
        let ended: Vec<_> = ended.flat_map(tasks).collect();
        let started = path.iter().skip(keep).copied().flat_map(tasks);
        let log: Vec<_> = ended
            .iter()
            .rev()
            .map(|task| format!("-{task}"))
            .chain(started.map(|task| format!("+{task}")))
            .collect();
        assert_eq!(world.log, log, "tree {seed}, tick {tick}");

        // Said without the rules above: when the first condition of the root starts to hold, and
        // without any event, the character is where it leads.
        if let Some((limits, target)) = nodes[0].on_when.first() {
            let holds = rules.all_hold(limits);
            if holds
                && quiet > STOPS_AFTER
                && rules.failed.is_empty()
                && rules.reachable(*target)
                && happened.is_empty()
                && !before.path.contains(target)
            {
                assert!(path.contains(target), "tree {seed}, tick {tick}");
            }
            quiet = if holds { 0 } else { quiet + 1 };
        }

        now.finished = path
            .iter()
            .filter_map(|&s| Some((s, result(&names, &world, s, nodes[s].tasks)?)))
            .collect();
    }
}

#[test]
fn every_step_follows_the_written_rules_on_random_trees() {
    for seed in 0..TREES {
        play(seed);
    }
}
