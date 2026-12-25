//! `proofs/state-tree/StateTree.tla` on the real code: the same tree, the same inputs, the same
//! promises, in every situation that the model reaches.
//!
//! As in the model, a witness notes what transitions really chose. The promises trust it, and not
//! the list that the AI keeps.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Condition, Consideration, Curve, EventId, FactId, Facts, Input, Pick, Place, Run, Saved,
    SavedErrand, Score, StateDef, Status, TaskId, Tasks, Tree, TreeBuilder, Utility, Vocabulary,
};

type Name = &'static str;

/// Its first line says how many situations the model reaches. `proofs/check.sh` checks it.
const DESIGN: &str = include_str!("../../../proofs/state-tree/design.cfg");

const STATES: [Name; 6] = ["a", "g", "b", "h", "c", "d"];
const GROUPS: [(Name, [Name; 2]); 3] = [("root", ["a", "g"]), ("g", ["b", "h"]), ("h", ["c", "d"])];
const SHUT: [&[Name]; 11] = [
    &[],
    &["a"],
    &["g"],
    &["b"],
    &["h"],
    &["c"],
    &["d"],
    &["c", "d"],
    &["b", "h"],
    &["a", "g"],
    &["b", "c", "d"],
];

fn children(group: Name) -> Option<[Name; 2]> {
    GROUPS.iter().find(|(name, _)| *name == group).map(|g| g.1)
}

/// The path to a state, below the root.
fn path_to(state: Name) -> &'static [Name] {
    match state {
        "a" => &["a"],
        "g" => &["g"],
        "b" => &["g", "b"],
        "h" => &["g", "h"],
        "c" => &["g", "h", "c"],
        "d" => &["g", "h", "d"],
        _ => &[],
    }
}

/// `finished` leads to `after`, from any state. The groups in `empty` have no task.
fn tree(names: &Vocabulary, empty: &[Name], after: Option<Name>) -> Tree {
    let best = Pick::Best {
        keep_bonus: Score::new(0.2),
    };
    let state = |name: Name, inside: Vec<StateDef>| {
        let mut state = if inside.is_empty() {
            StateDef::leaf(name)
        } else {
            StateDef::group(name, best, inside)
        };
        if !empty.contains(&name) {
            state = state.task(name);
        }
        let score = Consideration::new(format!("score {name}"), 0.0, 1.0, Curve::Linear);
        state
            .utility(Utility::new(Score::ONE, vec![score]))
            .when(Condition::AtLeast(format!("open {name}"), 1.0))
    };
    let leads = |state: StateDef| match after {
        Some(after) => state.on_done(after).on_failed(after),
        None => state,
    };
    let h = state("h", vec![state("c", vec![]), state("d", vec![])]);
    let g = state("g", vec![state("b", vec![]), h]);
    let root = StateDef::group("root", best, [leads(state("a", vec![])), leads(g)]);
    let root = STATES
        .iter()
        .fold(root, |root, &target| root.on_event(target, target));
    let builder = TreeBuilder::new(names, root).allow_rings();
    builder.build().unwrap()
}

/// Where a character is, as the model says it: depths count from 1 below the root.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Situation {
    path: Vec<Name>,
    /// The states whose end still waits.
    finished: BTreeSet<usize>,
    errands: BTreeSet<Errand>,
    /// The witness.
    sent: BTreeSet<Sent>,
}

/// The depths of an errand: its transition, the first state that it entered, and where it is.
type Errand = [usize; 3];

/// A transition that the witness saw, by names. `from`: the state where it is written, or "root".
/// `to`: the state that it named last. `first`: the first active state that it entered. Once it is
/// over, the AI chooses again from there down to `to`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Sent {
    from: Name,
    to: Name,
    first: Option<Name>,
}

impl Sent {
    fn covers(&self, depth: usize) -> bool {
        path_to(self.from).len() < depth && depth <= path_to(self.to).len()
    }

    fn through(&self) -> impl Iterator<Item = usize> {
        let first = self.first.map(|first| path_to(first).len());
        first
            .into_iter()
            .flat_map(|first| first..=path_to(self.to).len())
    }

    fn crosses(&self, depth: usize) -> bool {
        self.covers(depth) && depth < path_to(self.to).len()
    }
}

impl Situation {
    fn active(&self, state: Name) -> bool {
        self.path.contains(&state)
    }

    fn above(&self, depth: usize) -> Name {
        if depth == 1 {
            "root"
        } else {
            self.path[depth - 2]
        }
    }

    /// The deepest state around both `state` and the first one that ends.
    fn around(&self, state: Name, from: usize) -> Name {
        if path_to(state).len() < from {
            state
        } else {
            self.above(from)
        }
    }
}

#[derive(Clone, Debug)]
struct Inputs {
    best: [Name; 3],
    /// The active states are so close to the best ones that their bonus keeps them.
    close: bool,
    shut: &'static [Name],
    /// The depths of the states that have finished.
    ends: BTreeSet<usize>,
    event: Option<Name>,
    after: Option<Name>,
    /// The sequences have been to `after` already.
    round: bool,
}

impl Inputs {
    fn new(best: [Name; 3], shut: &'static [Name]) -> Self {
        Self {
            best,
            close: false,
            shut,
            ends: BTreeSet::new(),
            event: None,
            after: None,
            round: false,
        }
    }

    /// The path to a state, with the best states below it.
    fn whole(&self, target: Name) -> Vec<Name> {
        let mut path = path_to(target).to_vec();
        while let Some(child) = path.last().and_then(|end| self.pick(end)) {
            path.push(child);
        }
        path
    }

    /// A group with nothing open inside is closed.
    fn open(&self, state: Name) -> bool {
        let inside = children(state).is_none_or(|inside| inside.iter().any(|s| self.open(s)));
        inside && !self.shut.contains(&state)
    }

    fn pick(&self, group: Name) -> Option<Name> {
        let index = GROUPS.iter().position(|(name, _)| *name == group)?;
        let [one, other] = GROUPS[index].1;
        [self.best[index], one, other]
            .into_iter()
            .find(|state| self.open(state))
    }

    fn opens(&self, target: Name) -> bool {
        path_to(target).iter().all(|state| self.open(state))
    }
}

struct Values(BTreeMap<FactId, f32>);

impl Facts for Values {
    fn number(&self, fact: FactId) -> f32 {
        self.0[&fact]
    }
}

/// The tasks of one step. Each has the name of its state.
struct Universe<'a> {
    names: &'a Vocabulary,
    /// States that had finished, and must go on saying so while they stay active.
    finished: BTreeSet<Name>,
    left: BTreeSet<usize>,
}

impl Universe<'_> {
    fn state(&self, task: TaskId) -> Name {
        let name = self.names.tasks.name(task).unwrap();
        STATES.into_iter().find(|s| *s == name).unwrap()
    }
}

impl Tasks for Universe<'_> {
    fn forget_all(&mut self) {}
    fn enter(&mut self, _: TaskId) {}
    fn resume(&mut self, _: TaskId) {}

    fn tick(&mut self, task: TaskId) -> Status {
        let state = self.state(task);
        if self.finished.contains(state) {
            Status::Done
        } else {
            Status::Running
        }
    }

    fn exit(&mut self, task: TaskId) {
        let state = self.state(task);
        self.finished.remove(state);
        self.left.insert(path_to(state).len());
    }
}

/// A character without any task.
struct Idle;

impl Tasks for Idle {
    fn forget_all(&mut self) {}
    fn enter(&mut self, _: TaskId) {}
    fn resume(&mut self, _: TaskId) {}
    fn tick(&mut self, _: TaskId) -> Status {
        Status::Running
    }
    fn exit(&mut self, _: TaskId) {}
}

struct World {
    names: Vocabulary,
    events: BTreeMap<Name, EventId>,
    empty: Vec<Name>,
    /// The same tree for each state that a finished one can lead to.
    trees: BTreeMap<Option<Name>, Tree>,
}

impl World {
    fn new(empty: Vec<Name>) -> Self {
        let mut names = Vocabulary::default();
        let mut events = BTreeMap::new();
        for state in STATES {
            names.facts.declare(format!("score {state}")).unwrap();
            names.facts.declare(format!("open {state}")).unwrap();
            names.tasks.declare(state).unwrap();
            events.insert(state, names.events.declare(state).unwrap());
        }
        let trees = [None]
            .into_iter()
            .chain(STATES.map(Some))
            .map(|after| (after, tree(&names, &empty, after)))
            .collect();
        Self {
            names,
            events,
            empty,
            trees,
        }
    }

    fn facts(&self, inputs: &Inputs) -> Values {
        let fact = |kind: &str, state: Name| {
            let name = format!("{kind} {state}");
            self.names.facts.get(&name).unwrap()
        };
        let mut values = BTreeMap::new();
        for state in STATES {
            let best = inputs.best.contains(&state);
            let other = if inputs.close { 0.8 } else { 0.3 };
            values.insert(fact("score", state), if best { 0.9 } else { other });
            let open = !inputs.shut.contains(&state);
            values.insert(fact("open", state), f32::from(u8::from(open)));
        }
        Values(values)
    }

    /// One step of the real AI. Also returns the depths of the states it left.
    fn step(
        &self,
        saved: &Saved,
        before: &Situation,
        inputs: &Inputs,
        facts: &Values,
    ) -> (Saved, BTreeSet<usize>) {
        let tree = &self.trees[&inputs.after];
        let mut given = saved.clone();
        given.finished = inputs.ends.iter().map(|&d| (d, Status::Done)).collect();
        for errand in &mut given.errands {
            let here = before.path[errand.stage - 1];
            let been = inputs.after.filter(|_| inputs.round);
            errand.been = been.into_iter().chain([here]).map(str::to_owned).collect();
        }
        let mut run = tree.restore(&given).unwrap();
        let events: Vec<_> = inputs.event.iter().map(|e| self.events[e]).collect();
        let mut universe = Universe {
            names: &self.names,
            finished: inputs.ends.iter().map(|&d| before.path[d - 1]).collect(),
            left: BTreeSet::new(),
        };
        let input = Input {
            now: Tick(0),
            facts,
            events: &events,
        };
        tree.step(&mut run, &input, &mut universe);
        (tree.save(&run), universe.left)
    }
}

fn situation(saved: &Saved, sent: BTreeSet<Sent>) -> Situation {
    let mut path = Vec::new();
    if let Place::States(states) = &saved.place {
        let name = |state: &str| STATES.into_iter().find(|s| *s == state);
        path.extend(states.iter().filter_map(|s| name(&s.name)));
    }
    let depths = |errand: &SavedErrand| [errand.owner, errand.entered, errand.stage];
    Situation {
        path,
        finished: saved.finished.iter().map(|f| f.0).collect(),
        errands: saved.errands.iter().map(depths).collect(),
        sent,
    }
}

/// Checks the promises on one step, and returns the witness after it. This is `Checks` in the model,
/// without the conditions.
#[expect(
    clippy::too_many_lines,
    reason = "it follows `Checks` line by line, to compare the two"
)]
fn check(
    world: &World,
    inputs: &Inputs,
    before: &Situation,
    after: &[Name],
    left: &BTreeSet<usize>,
) -> BTreeSet<Sent> {
    let context = || {
        format!(
            "{before:?}, {inputs:?}, empty {:?} -> {after:?}",
            world.empty
        )
    };
    let path = &before.path;
    let ends = &inputs.ends;
    let depth = |state: Name| path_to(state).len();
    let never = 9;
    let fork = |other: &[Name]| {
        let lengths = path.len().max(other.len());
        let differs = (1..=lengths).find(|&d| path.get(d - 1) != other.get(d - 1));
        differs.unwrap_or(never)
    };
    // The first depth that changed or started over. An empty group leaves no trace of the latter,
    // but the state inside it does.
    let from = left.first().copied().unwrap_or(never).min(fork(after));

    let mut live = before.sent.clone();
    let jumps = inputs.event.is_some_and(|target| !before.active(target));
    if let Some(named) = inputs.event.filter(|_| !jumps) {
        let at = depth(named);
        let waits = live.iter().any(|sent| sent.crosses(at));
        if (waits || !ends.contains(&at)) && !live.iter().any(|sent| sent.covers(at)) {
            live.insert(Sent {
                from: "root",
                to: named,
                first: None,
            });
        }
    }
    let waits = |&at: &usize| live.iter().any(|sent| sent.crosses(at));
    let acts: BTreeSet<_> = ends.iter().copied().filter(|at| !waits(at)).collect();
    let first = acts.first().copied();
    let there: BTreeSet<_> = first
        .into_iter()
        .flat_map(|first| live.iter().filter(move |sent| depth(sent.to) <= first))
        .filter(|sent| {
            let goes = inputs.after.is_some_and(|after| {
                !inputs.whole(after).contains(&sent.to) || path_to(sent.to).contains(&after)
            });
            Some(depth(sent.to)) == first || goes
        })
        .cloned()
        .collect();
    let circle = if there.is_empty() {
        first.is_some_and(|first| inputs.after == Some(path[first - 1]))
    } else {
        // It has been to the state where it is, and `round` says whether it has been to others.
        let been = |sent: &Sent| Some(sent.to) == inputs.after;
        there
            .iter()
            .any(|sent| been(sent) || inputs.round && before.sent.contains(sent))
    };
    let leads = !jumps && first.is_some() && inputs.after.is_some() && !circle;
    let mut over = BTreeSet::new();
    if let Some(first) = first.filter(|_| !jumps && !leads) {
        over.clone_from(&there);
        // A group without a task is done when nothing is left to do inside.
        let mut before = None;
        while before != Some(over.len()) {
            before = Some(over.len());
            let entered = |sent: &Sent| sent.first.map(depth);
            let tops: Vec<_> = over.iter().filter_map(entered).chain([first]).collect();
            over.extend(
                live.iter()
                    .filter(|sent| {
                        let to = depth(sent.to);
                        let idle = |&top: &usize| {
                            let mut around = path[to - 1..top.max(to + 1) - 1].iter();
                            around.all(|state| world.empty.contains(state))
                        };
                        to < first && tops.iter().any(idle)
                    })
                    .cloned(),
            );
        }
    }
    // When a state ends, so does what a transition did there or inside. Then nothing keeps the
    // states above it on its behalf, and the AI chooses again there.
    let going_until = |end: usize| {
        let goes_on = |sent: &&Sent| !over.contains(*sent) && depth(sent.to) < end;
        live.iter().partition::<Vec<_>, _>(goes_on)
    };
    let is_lost = |at: usize, end: usize| {
        let active = path[at - 1];
        let (still, gone) = going_until(end);
        let safe = still.iter().any(|sent| sent.covers(at));
        let free = gone.iter().any(|sent| sent.through().any(|led| led == at));
        !inputs.open(active)
            || !safe && Some(active) != inputs.pick(before.above(at)) && (!inputs.close || free)
    };
    let stops = first.filter(|_| !jumps && !leads).unwrap_or(never);
    let mut end = stops;
    let mut safe = false;
    while let Some(at) = (1..=path
        .len()
        .min(end - 1)
        .min(first.map_or(never, |first| first - 1)))
        .find(|&at| is_lost(at, end))
    {
        safe = going_until(end).0.iter().any(|sent| sent.covers(at));
        end = at;
    }
    let lost = if end < stops {
        Some(end)
    } else {
        (1..=path.len()).find(|&at| is_lost(at, stops))
    };
    let safe = |at: usize| {
        if Some(at) == lost && end < stops {
            safe
        } else {
            let end = if at < end { end } else { stops };
            going_until(end).0.iter().any(|sent| sent.covers(at))
        }
    };
    let highest = |states: &mut dyn Iterator<Item = usize>, path: &[Name]| {
        states.min().map(|at| path[at - 1])
    };

    let better_above = lost.is_some_and(|lost| first.is_some_and(|first| lost < first));
    let goal = if jumps { inputs.event } else { inputs.after };
    if let Some(goal) = goal.filter(|_| jumps || leads && !better_above) {
        let whole = inputs.whole(goal);
        assert_eq!(
            after,
            whole,
            "the transition leads elsewhere: {}",
            context()
        );
        let cut = if jumps {
            fork(&whole)
        } else {
            fork(&whole).min(first.unwrap_or(never))
        };
        assert_eq!(from, cut, "it starts too much over: {}", context());
        let mut sent = Sent {
            from: "root",
            to: goal,
            first: None,
        };
        let edge = cut.min(depth(goal));
        let mut goes_on = live.clone();
        if leads {
            goes_on.retain(|sent| !there.contains(sent));
            let origins = there.iter().map(|sent| before.around(sent.from, edge));
            let highest = origins.min_by_key(|from| depth(from));
            let ended = path[first.unwrap() - 1];
            sent.from = highest.unwrap_or_else(|| before.around(ended, edge));
        }
        // What the others that go had led to is still to choose, after the new one.
        let mut leaves = live
            .iter()
            .filter(|sent| there.contains(sent) && leads || depth(sent.to) >= cut);
        let led = leaves
            .by_ref()
            .flat_map(Sent::through)
            .filter(|&at| at < cut);
        let mut led = led.chain(cut..=depth(goal)).filter(|&at| at <= depth(goal));
        sent.first = highest(&mut led, after);
        goes_on.retain(|sent| depth(sent.to) < cut);
        goes_on.insert(sent);
        return goes_on;
    }

    let ends_on_a_leaf = after.last().is_some_and(|end| children(end).is_none());
    let waits = after.is_empty() && inputs.pick("root").is_none();
    assert!(ends_on_a_leaf || waits, "nothing to do: {}", context());
    if from <= path.len() {
        let closed = !inputs.open(path[from - 1]);
        let undone = safe(from) && !acts.contains(&from) && !closed;
        assert!(!undone, "a transition is undone: {}", context());
        let chosen_again = path.get(from - 1) == after.get(from - 1);
        let restarts = chosen_again && !ends.contains(&from);
        assert!(!restarts, "a state that runs starts over: {}", context());
        let too_early = ends.contains(&from) && !acts.contains(&from) && lost != Some(from);
        assert!(!too_early, "an end does not wait: {}", context());
    }
    if let Some(first) = first {
        assert!(from <= first, "a result is ignored: {}", context());
    }
    if let Some(lost) = lost.filter(|&lost| from >= lost || !acts.contains(&from)) {
        let best = inputs.pick(before.above(lost));
        let replaced = from == lost && after.get(lost - 1).copied() == best;
        assert!(replaced, "a better state loses: {}", context());
    }
    // Where another transition keeps the character, the AI chooses again after that one.
    let (still, gone) = going_until(from);
    let waits = |sent: &Sent| {
        let led = gone.iter().flat_map(|gone| gone.through());
        let own = sent.first.map(depth);
        let mut led = led.filter(|&at| sent.covers(at)).chain(own);
        Sent {
            first: highest(&mut led, path),
            ..sent.clone()
        }
    };
    still.into_iter().map(waits).collect()
}

/// The parts of the inputs that do not depend on the situation.
fn worlds() -> Vec<([Name; 3], &'static [Name])> {
    let mut all = Vec::new();
    for root in ["a", "g"] {
        for g in ["b", "h"] {
            for h in ["c", "d"] {
                all.extend(SHUT.map(|shut| ([root, g, h], shut)));
            }
        }
    }
    // A closed state is never the best, so this is another input under a new name.
    all.retain(|&(best, shut)| {
        let inputs = Inputs::new(best, shut);
        best.iter().zip(GROUPS).all(|(best, (_, inside))| {
            inputs.open(best)
                || !inside.iter().any(|state| inputs.open(state)) && *best == inside[0]
        })
    });
    all
}

/// All that a step can be given in this situation.
fn all_inputs(world: &World, before: &Situation) -> Vec<Inputs> {
    let any = || STATES.map(Some).into_iter();
    let mut all = Vec::new();
    let can_end: Vec<_> = (1..=before.path.len())
        .filter(|at| !world.empty.contains(&before.path[at - 1]))
        .collect();
    let subsets = (0..1 << can_end.len()).map(|mask| {
        let chosen = can_end.iter().enumerate();
        let chosen = chosen.filter(move |(bit, _)| mask & (1 << bit) != 0);
        chosen.map(|(_, &at)| at).collect::<BTreeSet<_>>()
    });
    for ends in subsets.filter(|ends| ends.is_superset(&before.finished)) {
        for (best, shut) in worlds() {
            let inputs = Inputs {
                ends: ends.clone(),
                ..Inputs::new(best, shut)
            };
            let reachable = |target: &Option<Name>| target.is_none_or(|t| inputs.opens(t));
            // The bonus only counts for a state that is not the best.
            let mut active = before.path.iter().enumerate();
            let only_best = active.all(|(i, &s)| inputs.pick(before.above(i + 1)) == Some(s));
            for event in any().chain([None]).filter(reachable) {
                let jumps = event.is_some_and(|event| !before.active(event));
                for after in any().chain([None]).filter(reachable) {
                    if after.is_some() && (jumps || ends.is_empty()) {
                        continue;
                    }
                    for (close, round) in
                        [(false, false), (false, true), (true, false), (true, true)]
                    {
                        if close && (jumps || only_best)
                            || round && (after.is_none() || before.sent.is_empty())
                        {
                            continue;
                        }
                        all.push(Inputs {
                            close,
                            event,
                            after,
                            round,
                            ..inputs.clone()
                        });
                    }
                }
            }
        }
    }
    all
}

/// Every situation that can be reached when the groups in `empty` have no task.
fn explore(empty: Vec<Name>) -> usize {
    let world = World::new(empty);
    // As in the model, the character starts with nothing open.
    let mut run = Run::default();
    let nothing = Inputs::new(["a", "b", "c"], &["a", "g"]);
    let input = Input {
        now: Tick(0),
        facts: &world.facts(&nothing),
        events: &[],
    };
    let tree = &world.trees[&None];
    tree.step(&mut run, &input, &mut Idle);
    let saved = tree.save(&run);

    let first = situation(&saved, BTreeSet::new());
    let mut seen = BTreeSet::from([first.clone()]);
    let mut waiting = vec![(saved, first)];
    while let Some((saved, before)) = waiting.pop() {
        let mut facts = BTreeMap::new();
        for inputs in all_inputs(&world, &before) {
            let around = (inputs.best, inputs.shut, inputs.close);
            let facts = facts.entry(around).or_insert_with(|| world.facts(&inputs));
            let (mut next, left) = world.step(&saved, &before, &inputs, facts);
            let mut after = situation(&next, BTreeSet::new());
            after.sent = check(&world, &inputs, &before, &after.path, &left);
            // Only the ends that wait are remembered. Every other one is an input of the next step.
            let stays = left.first().copied().unwrap_or(9);
            after
                .finished
                .retain(|at| inputs.ends.contains(at) && *at < stays);
            next.finished.retain(|(at, _)| after.finished.contains(at));
            if seen.insert(after.clone()) {
                waiting.push((next, after));
            }
        }
    }
    seen.len()
}

#[test]
fn every_choice_keeps_the_promises_of_the_model() {
    let first_line = DESIGN.lines().next().unwrap();
    let count = first_line.strip_prefix(r"\* situations: ").unwrap();
    let of_the_model: usize = count.parse().unwrap();
    let found = std::thread::scope(|scope| {
        let runs = [vec![], vec!["g"], vec!["h"], vec!["g", "h"]]
            .map(|empty| scope.spawn(|| explore(empty)));
        runs.map(|run| run.join().unwrap())
    });
    assert_eq!(found.iter().sum::<usize>(), of_the_model);
}
