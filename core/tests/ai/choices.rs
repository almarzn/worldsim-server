//! `proofs/state-tree/StateTree.tla` on the real code: the same tree, the same inputs, the same
//! promises, in every situation that the model reaches.
//!
//! As in the model, a witness notes what transitions really chose. The promises trust it, and not
//! the list that the AI keeps.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Condition, Consideration, Curve, EventId, FactId, Facts, Input, Pick, Place, Run, Saved,
    Score, StateDef, Status, TaskId, Tasks, Tree, TreeBuilder, Utility, Vocabulary,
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
fn path_to(state: Name) -> Vec<Name> {
    match GROUPS.iter().find(|(_, inside)| inside.contains(&state)) {
        Some(&(group, _)) => [path_to(group), vec![state]].concat(),
        None => Vec::new(),
    }
}

/// `finished` leads to `after`, from any state. The groups in `empty` have no task.
fn tree(names: &Vocabulary, empty: &[Name], after: Option<Name>) -> Tree {
    let best = Pick::Best {
        keep_bonus: Score::ZERO,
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
    finished: BTreeSet<usize>,
    held: BTreeSet<usize>,
    /// The witness.
    chosen: BTreeSet<usize>,
}

impl Situation {
    fn active(&self, state: Name) -> Option<usize> {
        self.path.iter().position(|&s| s == state).map(|d| d + 1)
    }

    fn above(&self, depth: usize) -> Name {
        if depth == 1 {
            "root"
        } else {
            self.path[depth - 2]
        }
    }

    /// The groups without a task around a finished state, up to the first that has one.
    fn released(&self, empty: &[Name]) -> BTreeSet<usize> {
        let mut released = BTreeSet::new();
        for &finished in &self.finished {
            for depth in (1..finished).rev() {
                if !empty.contains(&self.path[depth - 1]) {
                    break;
                }
                released.insert(depth);
            }
        }
        released
    }
}

#[derive(Debug)]
struct Inputs {
    best: [Name; 3],
    shut: &'static [Name],
    event: Option<Name>,
    after: Option<Name>,
}

impl Inputs {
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
    /// Depths of the states whose tasks finish.
    ends: &'a BTreeSet<usize>,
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
        if self.finished.contains(state) || self.ends.contains(&path_to(state).len()) {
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
            values.insert(fact("score", state), if best { 0.9 } else { 0.3 });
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
        ends: &BTreeSet<usize>,
    ) -> (Saved, BTreeSet<usize>) {
        let tree = &self.trees[&inputs.after];
        let mut run = tree.restore(saved).unwrap();
        let events: Vec<_> = inputs.event.iter().map(|e| self.events[e]).collect();
        let finished = before.finished.iter();
        let mut universe = Universe {
            names: &self.names,
            ends,
            finished: finished.map(|&d| before.path[d - 1]).collect(),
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

fn below_root(depths: impl Iterator<Item = usize>) -> BTreeSet<usize> {
    depths.filter(|&depth| depth > 0).collect()
}

fn situation(saved: &Saved, chosen: BTreeSet<usize>) -> Situation {
    let mut path = Vec::new();
    if let Place::States(states) = &saved.place {
        let name = |state: &str| STATES.into_iter().find(|s| *s == state);
        path.extend(states.iter().filter_map(|s| name(&s.name)));
    }
    Situation {
        path,
        finished: below_root(saved.finished.iter().map(|f| f.0)),
        held: below_root(saved.held.iter().copied()),
        chosen,
    }
}

/// Checks the promises on one step, and returns the witness after it.
fn check(
    world: &World,
    inputs: &Inputs,
    before: &Situation,
    after: &[Name],
    left: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    let context = || {
        format!(
            "{before:?}, {inputs:?}, empty {:?} -> {after:?}",
            world.empty
        )
    };
    let lengths = before.path.len().max(after.len());
    let differs = (1..=lengths).find(|&d| before.path.get(d - 1) != after.get(d - 1));
    let never = 9;
    // The first depth that changed or started over. An empty group leaves no trace of the latter,
    // but the state inside it does.
    let from = differs
        .into_iter()
        .chain(left.first().copied())
        .min()
        .unwrap_or(never);

    let opened = inputs.event.filter(|&event| inputs.opens(event));
    let named = opened.and_then(|event| before.active(event));
    let jumps = opened.is_some() && named.is_none();
    let released = before.released(&world.empty);
    let mut safe: BTreeSet<_> = before.chosen.difference(&released).copied().collect();
    safe.extend(named);
    let safe: BTreeSet<_> = safe.difference(&before.finished).copied().collect();

    let first = before.finished.first().copied();
    let handled = first.and(inputs.after).filter(|&after| inputs.opens(after));
    let lost = (1..=before.path.len()).find(|&depth| {
        let active = before.path[depth - 1];
        !inputs.open(active)
            || !safe.contains(&depth) && Some(active) != inputs.pick(before.above(depth))
    });
    // A better state above the finished one comes before its transition.
    let to_target = |target: Name| {
        let path = path_to(target);
        let limit = match first {
            Some(first) if !jumps => first,
            _ => never,
        };
        let mut full = path.clone();
        while let Some(child) = inputs.pick(full.last().copied().unwrap()) {
            full.push(child);
        }
        let lengths = full.len().max(before.path.len());
        let fork = (1..=lengths).find(|&d| before.path.get(d - 1) != full.get(d - 1));
        (path.len(), full, fork.unwrap_or(never).min(limit))
    };
    let transition = if jumps {
        opened.map(to_target)
    } else {
        handled
            .map(to_target)
            .filter(|_| lost.is_none_or(|lost| first.is_some_and(|first| first <= lost)))
    };

    if let Some((depth, full, expected)) = transition {
        assert_eq!(after, full, "the transition leads elsewhere: {}", context());
        assert!(
            from >= expected,
            "a state that runs starts over: {}",
            context()
        );
        let mut chosen: BTreeSet<_> = safe.into_iter().filter(|&d| d < expected).collect();
        chosen.extend(expected..=depth);
        chosen.insert(depth);
        return chosen;
    }
    let ends_on_a_leaf = after.last().is_some_and(|end| children(end).is_none());
    let waits = after.is_empty() && inputs.pick("root").is_none();
    assert!(ends_on_a_leaf || waits, "nothing to do: {}", context());
    if from <= before.path.len() && safe.contains(&from) {
        let closed = !inputs.open(before.path[from - 1]);
        assert!(closed, "a transition is undone: {}", context());
    }
    if from <= before.path.len() && !before.finished.contains(&from) {
        assert_ne!(
            before.path.get(from - 1),
            after.get(from - 1),
            "a state that runs starts over: {}",
            context()
        );
    }
    if let Some(first) = first {
        assert!(from <= first, "a result is ignored: {}", context());
    }
    if let Some(lost) = lost {
        let restarted = from < lost && before.finished.contains(&from);
        let best = inputs.pick(before.above(lost));
        let replaced = from == lost && after.get(lost - 1).copied() == best;
        assert!(restarted || replaced, "a better state loses: {}", context());
    }
    safe.into_iter().filter(|&d| d < from).collect()
}

fn all_inputs(finished: bool) -> Vec<Inputs> {
    let any = || [None].into_iter().chain(STATES.map(Some));
    let mut all = Vec::new();
    for root in ["a", "g"] {
        for g in ["b", "h"] {
            for h in ["c", "d"] {
                for shut in SHUT {
                    let best = [root, g, h];
                    let inputs = Inputs {
                        best,
                        shut,
                        event: None,
                        after: None,
                    };
                    // A closed state is never the best, so this is another input under a new name.
                    let fits = best.iter().zip(GROUPS).all(|(best, (_, inside))| {
                        inputs.open(best) || !inside.iter().any(|state| inputs.open(state))
                    });
                    for event in any().filter(|_| fits) {
                        for after in any().filter(|after| finished || after.is_none()) {
                            all.push(Inputs {
                                best,
                                shut,
                                event,
                                after,
                            });
                        }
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
    let ends: Vec<BTreeSet<usize>> = (0..8)
        .map(|mask| (1..=3).filter(|d| mask & (1 << (d - 1)) != 0).collect())
        .collect();
    let inputs = [false, true].map(|finished| {
        let all = all_inputs(finished).into_iter();
        all.map(|inputs| (world.facts(&inputs), inputs))
            .collect::<Vec<_>>()
    });

    // As in the model, the character starts with nothing open.
    let mut run = Run::default();
    let nothing = Inputs {
        best: ["a", "b", "c"],
        shut: &["a", "g"],
        event: None,
        after: None,
    };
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
    let mut tried = BTreeSet::new();
    let mut waiting = vec![(saved, first)];
    while let Some((saved, before)) = waiting.pop() {
        for (facts, inputs) in &inputs[usize::from(!before.finished.is_empty())] {
            let (next, left) = world.step(&saved, &before, inputs, facts, &ends[0]);
            let after = situation(&next, BTreeSet::new());
            let chosen = check(&world, inputs, &before, &after.path, &left);
            // What the tasks answer comes after the choice, so each result is tried once.
            if !tried.insert((after, chosen.clone())) {
                continue;
            }
            for ends in &ends {
                let (next, _) = world.step(&saved, &before, inputs, facts, ends);
                let after = situation(&next, chosen.clone());
                if seen.insert(after.clone()) {
                    waiting.push((next, after));
                }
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
