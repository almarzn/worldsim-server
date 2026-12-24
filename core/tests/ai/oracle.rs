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
const TICKS: u64 = 40;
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
}

/// The states of a character: the active ones from the root down, those that a transition
/// protects, and those that finished, with whether they succeeded.
#[derive(Default)]
struct Situation {
    path: Vec<usize>,
    protected: BTreeSet<usize>,
    finished: BTreeMap<usize, bool>,
}

/// What the rules say about one step.
struct Expected {
    path: Vec<usize>,
    /// How many of the first states neither end nor start over.
    keep: usize,
    protected: BTreeSet<usize>,
}

struct Rules<'a> {
    nodes: &'a [Node],
    facts: &'a [f32; 4],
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

    fn choose(&self, group: usize) -> Option<usize> {
        let mut open = self.nodes[group].children.iter().copied();
        let first = open.find(|&child| self.open(child))?;
        if self.nodes[group].takes_first {
            return Some(first);
        }
        let others = open.filter(|&child| self.open(child));
        Some(others.fold(first, |best, child| {
            if self.score(child) > self.score(best) {
                child
            } else {
                best
            }
        }))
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

    /// A transition: the way to its target, then the best states below.
    fn lead(
        &self,
        now: &[usize],
        target: usize,
        most: usize,
        protected: &BTreeSet<usize>,
    ) -> Expected {
        let way = self.way(target);
        let path = self.down(way.clone());
        let common = now.iter().zip(&path).take_while(|(a, b)| a == b).count();
        let keep = common.min(most);
        let mut still = only(protected, &path[..keep]);
        still.extend(way.iter().skip(keep));
        still.insert(target);
        Expected {
            path,
            keep,
            protected: still,
        }
    }

    fn step(&self, now: &Situation, events: &[usize]) -> Expected {
        let path = &now.path;
        let active = if path.is_empty() {
            vec![0]
        } else {
            path.clone()
        };
        let mut protected = now.protected.clone();
        for &finished in now.finished.keys() {
            protected.remove(&finished);
            let mut around = self.nodes[finished].parent;
            while let Some(group) = around.filter(|&group| self.nodes[group].tasks == 0) {
                protected.remove(&group);
                around = self.nodes[group].parent;
            }
        }

        let mut handled = BTreeSet::new();
        for &state in active.iter().rev() {
            for &(event, target) in &self.nodes[state].on_event {
                if !events.contains(&event) || handled.contains(&event) || !self.reachable(target) {
                    continue;
                }
                if !path.contains(&target) {
                    return self.lead(path, target, usize::MAX, &protected);
                }
                handled.insert(event);
                if !now.finished.contains_key(&target) {
                    protected.insert(target);
                }
            }
        }

        let mut named = Vec::new();
        for &state in &active {
            for (limits, target) in &self.nodes[state].on_when {
                if !self.all_hold(limits) || !self.reachable(*target) {
                    continue;
                }
                let way = self.way(*target);
                if path.contains(target) {
                    named = if way.len() > named.len() { way } else { named };
                } else if way.starts_with(&named) {
                    return self.lead(path, *target, usize::MAX, &protected);
                }
            }
        }

        for (depth, &state) in path.iter().enumerate() {
            let above = &path[..depth];
            if let Some(&done) = now.finished.get(&state) {
                let around = path[..=depth].iter().rev();
                let next = around
                    .flat_map(|&s| {
                        let node = &self.nodes[s];
                        if done { &node.on_done } else { &node.on_failed }
                    })
                    .copied()
                    .find(|&target| self.reachable(target) && self.way(target).starts_with(&named));
                if let Some(target) = next {
                    return self.lead(path, target, depth, &protected);
                }
                let from = [above, &named, &[0]].into_iter().max_by_key(|p| p.len());
                return Expected {
                    path: self.down(from.unwrap().to_vec()),
                    keep: depth,
                    protected: only(&protected, above),
                };
            }
            let Some(&group) = above.last() else {
                continue;
            };
            let compared = !self.nodes[group].takes_first
                && !protected.contains(&state)
                && !named.contains(&state);
            let beaten = |best| self.score(best) > self.score(state) + self.nodes[group].bonus;
            if !self.open(state) || compared && self.choose(group).is_some_and(beaten) {
                return Expected {
                    path: self.down(above.to_vec()),
                    keep: depth,
                    protected: only(&protected, above),
                };
            }
        }
        Expected {
            path: self.down(active),
            keep: path.len(),
            protected,
        }
    }
}

fn only(protected: &BTreeSet<usize>, path: &[usize]) -> BTreeSet<usize> {
    let kept = path.iter().filter(|state| protected.contains(state));
    kept.copied().collect()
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
        let rules = Rules {
            nodes: &nodes,
            facts: &values,
        };
        let expected = rules.step(&now, &happened);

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
        assert_eq!(path, expected.path, "tree {seed}, tick {tick}");
        if expected.keep < now.path.len() || path.len() != now.path.len() {
            since = Tick(tick);
        }
        assert_eq!(run.since(), since, "tree {seed}, tick {tick}");
        let tasks = |state: usize| (0..nodes[state].tasks).map(move |t| format!("{state}.{t}"));
        let ended = now.path.iter().skip(expected.keep).copied();
        let ended: Vec<_> = ended.flat_map(tasks).collect();
        let started = path.iter().skip(expected.keep).copied().flat_map(tasks);
        let log: Vec<_> = ended
            .iter()
            .rev()
            .map(|task| format!("-{task}"))
            .chain(started.map(|task| format!("+{task}")))
            .collect();
        assert_eq!(world.log, log, "tree {seed}, tick {tick}");

        // Said without the rules above: as long as the first condition of the root holds, and
        // without any event, the character is where it leads.
        let conditions = &nodes[0].on_when;
        let leads = conditions
            .iter()
            .find(|(limits, target)| rules.all_hold(limits) && rules.reachable(*target));
        if let (Some((_, target)), true) = (leads, happened.is_empty()) {
            assert!(path.contains(target), "tree {seed}, tick {tick}");
        }

        let finished = path
            .iter()
            .filter_map(|&s| Some((s, result(&names, &world, s, nodes[s].tasks)?)))
            .collect();
        now = Situation {
            path,
            protected: expected.protected,
            finished,
        };
    }
}

#[test]
fn every_step_follows_the_written_rules_on_random_trees() {
    for seed in 0..TREES {
        play(seed);
    }
}
