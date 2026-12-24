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
    retry_after: u64,
}

/// The n-th condition that leads somewhere, among those written on a state.
type Clause = (usize, usize);

/// What a character is in the middle of.
#[derive(Clone, Default)]
struct Situation {
    /// The active states, from the root down.
    path: Vec<usize>,
    /// Those that a transition chose. Scores leave them alone.
    protected: BTreeSet<usize>,
    /// Those where an event or an end led. Conditions that were true already leave them alone.
    sequence: BTreeSet<usize>,
    /// The states that finished, and whether they succeeded.
    finished: BTreeMap<usize, bool>,
    /// The conditions that were true, and those among them that have had their turn.
    was_true: BTreeSet<Clause>,
    had_turn: BTreeSet<Clause>,
    /// The states that failed, and the tick when scores can take them again.
    failed: BTreeMap<usize, u64>,
}

struct Rules<'a> {
    nodes: &'a [Node],
    facts: &'a [f32; 4],
    failed: BTreeSet<usize>,
}

/// What leads to a state.
#[derive(Clone, Copy, PartialEq)]
enum By {
    Event,
    End,
    Condition,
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
        if node.takes_first {
            return open.first().copied();
        }
        if !open.iter().all(|&child| self.skipped(child)) {
            open.retain(|&child| !self.skipped(child));
        }
        let better = |best, child| {
            if self.score(child) > self.score(best) {
                child
            } else {
                best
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

    fn is_true(&self, (state, n): Clause, had_turn: &BTreeSet<Clause>) -> bool {
        let (limits, target) = &self.nodes[state].on_when[n];
        self.all_hold(limits) && (self.reachable(*target) || had_turn.contains(&(state, n)))
    }

    fn all_true(&self, path: &[usize], had_turn: &BTreeSet<Clause>) -> Vec<Clause> {
        let clauses = path
            .iter()
            .flat_map(|&state| (0..self.nodes[state].on_when.len()).map(move |n| (state, n)));
        clauses
            .filter(|&clause| self.is_true(clause, had_turn))
            .collect()
    }

    /// Where the conditions that have not had their turn lead.
    fn conditions_lead(&self, now: &Situation, all_true: &[Clause]) -> Option<usize> {
        // Every state that the character may go to is inside this one.
        let mut within: Vec<usize> = Vec::new();
        let sequence = now.path.iter().rposition(|s| now.sequence.contains(s));
        for &clause in all_true {
            if now.had_turn.contains(&clause) {
                continue;
            }
            let target = self.nodes[clause.0].on_when[clause.1].1;
            let way = self.way(target);
            let whole = self.down(way.clone());
            if now.path.contains(&target) {
                within = if way.len() > within.len() {
                    way
                } else {
                    within
                };
            } else if whole.starts_with(&within) {
                let busy = sequence.map_or(&[][..], |last| &now.path[..=last]);
                if !now.was_true.contains(&clause) || whole.starts_with(busy) {
                    return Some(target);
                }
                within = if busy.len() > within.len() {
                    busy.to_vec()
                } else {
                    within
                };
            }
        }
        None
    }

    /// A transition: the way to its target, then the best states below.
    fn lead(&self, now: &mut Situation, target: usize, by: By, most: usize) -> usize {
        let way = self.way(target);
        let path = self.down(way.clone());
        let common = now.path.iter().zip(&path).take_while(|(a, b)| a == b);
        let keep = common.count().min(most);
        if by == By::End {
            // The sequence leaves the state of a condition: that condition has had its turn.
            for clause in now.was_true.clone() {
                let target = self.nodes[clause.0].on_when[clause.1].1;
                if now.path[keep..].contains(&target) {
                    now.had_turn.insert(clause);
                }
            }
        }
        let keep = go(now, path, keep);
        let mut chosen = way[keep.min(way.len())..].to_vec();
        chosen.push(target);
        now.protected.extend(&chosen);
        if by != By::Condition {
            now.sequence.extend(chosen);
        }
        keep
    }

    /// Plays one step, and returns how many of the first states neither end nor start over.
    fn step(&mut self, now: &mut Situation, events: &[usize], tick: u64) -> usize {
        let active = if now.path.is_empty() {
            vec![0]
        } else {
            now.path.clone()
        };
        for &finished in now.finished.keys() {
            let mut over = vec![finished];
            let mut around = self.nodes[finished].parent;
            while let Some(group) = around.filter(|&group| self.nodes[group].tasks == 0) {
                over.push(group);
                around = self.nodes[group].parent;
            }
            now.protected.retain(|s| !over.contains(s));
            now.sequence.retain(|s| !over.contains(s));
        }
        now.failed.retain(|_, until| tick < *until);
        for (&state, &success) in &now.finished {
            if !success && self.end_leads(&now.path, state, false).is_none() {
                now.failed
                    .insert(state, tick + self.nodes[state].retry_after);
            }
        }
        self.failed = now.failed.keys().copied().collect();
        // A state that failed at this very step is skipped, even if it can be taken again at once.
        let all_true = self.all_true(&active, &now.had_turn);
        now.had_turn.retain(|clause| all_true.contains(clause));

        let event = self.event(now, &active, events);
        let condition = self.conditions_lead(now, &all_true);
        for &clause in &all_true {
            let target = self.nodes[clause.0].on_when[clause.1].1;
            if now.finished.contains_key(&target) {
                now.had_turn.insert(clause);
            }
        }
        let was_true = std::mem::replace(&mut now.was_true, all_true.iter().copied().collect());
        if let Some(target) = event {
            return self.lead(now, target, By::Event, usize::MAX);
        }
        if let Some(target) = condition {
            return self.lead(now, target, By::Condition, usize::MAX);
        }

        let mut named = Vec::new();
        for clause in all_true.iter().filter(|c| !now.had_turn.contains(c)) {
            let way = self.way(self.nodes[clause.0].on_when[clause.1].1);
            if now.path.starts_with(&way) && way.len() > named.len() {
                named = way;
            }
        }
        let Some((depth, over)) = self.first_to_go(now, &named) else {
            let path = self.down(active);
            let keep = now.path.len();
            return go(now, path, keep);
        };
        if let Some(success) = over
            && let Some(target) = self.end_leads(&now.path, now.path[depth], success)
        {
            return self.lead(now, target, By::End, depth);
        }
        if !now.finished.is_empty() {
            let again = Situation {
                was_true,
                ..now.clone()
            };
            if let Some(target) = self.conditions_lead(&again, &all_true) {
                return self.lead(now, target, By::Condition, usize::MAX);
            }
        }
        let above = if depth == 0 { &[0] } else { &now.path[..depth] };
        let back = over.is_some() && named.len() > above.len();
        let from = if back { named } else { above.to_vec() };
        let path = self.down(from);
        go(now, path, depth)
    }

    fn event(&self, now: &mut Situation, active: &[usize], events: &[usize]) -> Option<usize> {
        let mut handled = BTreeSet::new();
        for &state in active.iter().rev() {
            for &(event, target) in &self.nodes[state].on_event {
                if !events.contains(&event) || handled.contains(&event) || !self.reachable(target) {
                    continue;
                }
                if !now.path.contains(&target) {
                    return Some(target);
                }
                handled.insert(event);
                if !now.finished.contains_key(&target) {
                    now.protected.insert(target);
                    now.sequence.insert(target);
                }
            }
        }
        None
    }

    /// The first state from the root that is replaced, and its result if it finished.
    fn first_to_go(&self, now: &Situation, named: &[usize]) -> Option<(usize, Option<bool>)> {
        for (depth, &state) in now.path.iter().enumerate() {
            if let Some(&success) = now.finished.get(&state) {
                return Some((depth, Some(success)));
            }
            let Some(group) = self.nodes[state].parent else {
                continue;
            };
            let compared = !self.nodes[group].takes_first
                && !now.protected.contains(&state)
                && !named.contains(&state);
            let failed_inside = now.path[depth..].iter().any(|s| self.failed.contains(s));
            let beaten = |best| {
                self.score(best) > self.score(state) + self.nodes[group].bonus
                    || failed_inside && self.skipped(state) && !self.skipped(best)
            };
            if !self.open(state) || compared && self.choose(group).is_some_and(beaten) {
                return Some((depth, None));
            }
        }
        None
    }
}

/// Moves to `path`, where the first `keep` states go on.
fn go(now: &mut Situation, path: Vec<usize>, keep: usize) -> usize {
    let goes_on = path[..keep].to_vec();
    now.protected.retain(|s| goes_on.contains(s));
    now.sequence.retain(|s| goes_on.contains(s));
    now.had_turn.retain(|(s, _)| goes_on.contains(s) || *s == 0);
    now.failed.retain(|s, _| !path.contains(s));
    now.path = path;
    keep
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
    let mut held = false;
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
                && !held
                && rules.reachable(*target)
                && happened.is_empty()
                && !before.path.contains(target)
            {
                assert!(path.contains(target), "tree {seed}, tick {tick}");
            }
            held = holds;
        }

        now.finished = path
            .iter()
            .filter_map(|&s| Some((s, result(&names, &world, s, nodes[s].tasks)?)))
            .collect();
        now.was_true = rules.all_true(&path, &now.had_turn).into_iter().collect();
    }
}

#[test]
fn every_step_follows_the_written_rules_on_random_trees() {
    for seed in 0..TREES {
        play(seed);
    }
}
