use super::score::first_best;
use super::tree::{Kind, Pick, State, Trigger, all_hold};
use super::{Ai, Facts, Input, Score, StateId, TaskId, Tree};
use crate::Tick;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Done,
    Failed,
}

/// How tasks touch the world. The universe implements it.
///
/// A task is entered, then ticked at each step, then exited. On another server, or after a crash,
/// it is resumed instead of entered. A task that returned
/// [`Status::Done`] or [`Status::Failed`] is still ticked while it stays active, and must keep
/// returning it.
pub trait Tasks {
    /// The character starts from the top of its AI. Whatever tasks it still has end here, without
    /// `exit`: this AI may not know them. A new character has none.
    fn forget_all(&mut self);
    fn enter(&mut self, task: TaskId);
    /// The character arrives with this task already active. What `enter` did to the world has
    /// happened, and must not happen again.
    fn resume(&mut self, task: TaskId);
    fn tick(&mut self, task: TaskId) -> Status;
    fn exit(&mut self, task: TaskId);
}

/// Where one character is, in the AI that steps it. A new one has not started. To give it to
/// another AI, go through [`Ai::save`] and [`Ai::restore`], which compare the two.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub(crate) path: Vec<StateId>,
    pub(crate) since: Tick,
    /// The states of the path that finished at the last step, from the root down.
    pub(crate) finished: Vec<(usize, Status)>,
    /// Depths of the states a transition chose. Scores do not compare them away.
    pub(crate) held: Vec<usize>,
    /// Those of `held` where an event or an end led. The conditions that held already wait for them.
    pub(crate) firm: Vec<usize>,
    pub(crate) conditions: Vec<Known>,
    /// The states that failed, and until when scores leave them aside.
    pub(crate) aside: Vec<(StateId, Tick)>,
    /// False until `Tasks` has been told about the path, as after a restore.
    pub(crate) entered: bool,
}

impl Run {
    /// The active states, from the root down.
    pub fn path(&self) -> &[StateId] {
        &self.path
    }

    /// When the path last changed.
    pub fn since(&self) -> Tick {
        self.since
    }
}

/// A condition that leads somewhere, and that held at the last step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Known {
    state: StateId,
    /// Its place among those written on `state`.
    index: usize,
    /// The state it leads to has finished. It counts again once it has stopped holding.
    spent: bool,
}

/// A [`Run`] as plain data, to hand a character over or to keep it in a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub place: Place,
    pub since: Tick,
    /// Results not yet acted on, each with the depth of its state.
    pub finished: Vec<(usize, Status)>,
    /// Depths of the states a transition chose.
    pub held: Vec<usize>,
    /// Those of `held` where an event or an end led.
    pub firm: Vec<usize>,
    pub conditions: Vec<SavedCondition>,
    /// The states that failed, and until when scores leave them aside.
    pub aside: Vec<(String, Tick)>,
}

/// A condition that leads somewhere, and that held at the last step. If the next server does not
/// know it, it counts as one that starts to hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedCondition {
    pub state: String,
    /// Its place among those written on `state`.
    pub index: usize,
    /// The state it leads to has finished.
    pub spent: bool,
}

/// Where a saved character is, in the terms of its AI. Tasks go with it by name, so that a server
/// whose AI has changed does not resume a task that never started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// The active states of a [`Tree`], from the root down.
    States(Vec<SavedState>),
    /// The current task of a [`Script`](super::Script). `None` before the first step.
    Position(Option<Position>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedState {
    pub name: String,
    pub tasks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    /// Where the task is in the list.
    pub index: u16,
    pub task: String,
}

/// The saved place of a record that this AI cannot resume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreError {
    pub place: Place,
}

/// A new path, and how many of its first states stay active through the change.
struct Change {
    path: Vec<StateId>,
    keep: usize,
    /// The depth that a transition named, and what led there.
    target: Option<(usize, Cause)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cause {
    Event,
    End,
    Condition,
}

/// A condition that holds and leads to an open state, or that is spent.
struct Live {
    known: Known,
    /// Whether it held at the last step already.
    already: bool,
    target: StateId,
    path: Vec<StateId>,
}

/// What a choice depends on.
#[derive(Clone, Copy)]
struct Now<'a> {
    facts: &'a dyn Facts,
    aside: &'a [(StateId, Tick)],
}

fn hold(held: &mut Vec<usize>, depth: usize) {
    if let Err(index) = held.binary_search(&depth) {
        held.insert(index, depth);
    }
}

impl Now<'_> {
    fn is_aside(self, state: StateId) -> bool {
        self.aside.iter().any(|&(aside, _)| aside == state)
    }
}

/// Where the conditions lead, if they do, and how many of the first states they protect.
///
/// The one nearest to the root wins. Once its target is active, the others can only lead inside
/// that target. One that held already does not end a state where an event or an end led: it waits,
/// and so do those that it hides.
fn lead(run: &Run, live: &[Live]) -> (Option<(StateId, Vec<StateId>)>, usize) {
    let firm = run.firm.last().map_or(0, |depth| depth + 1);
    let (mut lead, mut inside, mut keeps) = (None, 0, 0);
    for condition in live.iter().filter(|condition| !condition.known.spent) {
        let path = &condition.path;
        if let Some(depth) = run.path.iter().position(|&s| s == condition.target) {
            inside = inside.max(depth + 1);
            keeps = keeps.max(depth + 1);
        } else if lead.is_none() && path.starts_with(&run.path[..inside]) {
            if condition.already && !path.starts_with(&run.path[..firm]) {
                inside = inside.max(firm);
            } else {
                lead = Some((condition.target, path.clone()));
            }
        }
    }
    (lead, keeps)
}

/// A transition to `target`, by a path that goes through it.
fn lead_to(run: &Run, target: StateId, path: Vec<StateId>, cause: Cause) -> Change {
    let depth = path.iter().position(|&s| s == target);
    Change {
        keep: common(&run.path, &path),
        target: depth.map(|depth| (depth, cause)),
        path,
    }
}

fn common(a: &[StateId], b: &[StateId]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

impl Ai for Tree {
    fn step(&self, run: &mut Run, input: &Input, tasks: &mut dyn Tasks) {
        // A run of another tree starts over.
        if !self.has_path(&run.path) {
            *run = Run::default();
        }
        if run.path.is_empty() {
            tasks.forget_all();
        } else if !run.entered {
            for task in run.path.iter().flat_map(|&s| &self.get(s).tasks) {
                tasks.resume(task.id);
            }
        }
        run.entered = true;
        let change = self.change(run, input);
        self.note(run, &change, input.facts);
        self.apply(run, change, input.now, tasks);
        self.tick(run, tasks);
    }

    fn save(&self, run: &Run) -> Saved {
        // A run of another tree starts over, so it is saved as a new one.
        let new = Run::default();
        let run = if self.has_path(&run.path) { run } else { &new };
        Saved {
            place: Place::States(run.path.iter().map(|&s| saved(self.get(s))).collect()),
            since: run.since,
            finished: run.finished.clone(),
            held: run.held.clone(),
            firm: run.firm.clone(),
            conditions: run
                .conditions
                .iter()
                .map(|known| SavedCondition {
                    state: self.get(known.state).name.clone(),
                    index: known.index,
                    spent: known.spent,
                })
                .collect(),
            aside: run
                .aside
                .iter()
                .map(|&(state, until)| (self.get(state).name.clone(), until))
                .collect(),
        }
    }

    fn restore(&self, saved: &Saved) -> Result<Run, RestoreError> {
        let refused = || RestoreError {
            place: saved.place.clone(),
        };
        let Place::States(states) = &saved.place else {
            return Err(refused());
        };
        let path = states
            .iter()
            .map(|state| {
                let found = self.state(&state.name)?;
                (self::saved(self.get(found)) == *state).then_some(found)
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(refused)?;
        if !self.has_path(&path) {
            return Err(refused());
        }
        let depths_in_order = saved.finished.windows(2).all(|w| w[0].0 < w[1].0)
            && saved.held.windows(2).all(|w| w[0] < w[1])
            && saved.firm.windows(2).all(|w| w[0] < w[1]);
        let holds_fit = saved.held.iter().all(|&depth| depth < path.len())
            && saved.firm.iter().all(|depth| saved.held.contains(depth));
        let results_fit = saved
            .finished
            .iter()
            .all(|&(depth, status)| depth < path.len() && status != Status::Running);
        // Only the root stays active with nothing open inside.
        let end_fits = path.len() <= 1 || matches!(self.get(path[path.len() - 1]).kind, Kind::Leaf);
        if !(depths_in_order && holds_fit && results_fit && end_fits) {
            return Err(refused());
        }
        Ok(Run {
            path,
            since: saved.since,
            finished: saved.finished.clone(),
            held: saved.held.clone(),
            firm: saved.firm.clone(),
            conditions: saved
                .conditions
                .iter()
                .filter_map(|known| {
                    Some(Known {
                        state: self.state(&known.state)?,
                        index: known.index,
                        spent: known.spent,
                    })
                })
                .collect(),
            aside: saved
                .aside
                .iter()
                .filter_map(|(state, until)| Some((self.state(state)?, *until)))
                .collect(),
            entered: false,
        })
    }
}

fn saved(state: &State) -> SavedState {
    SavedState {
        name: state.name.clone(),
        tasks: state.tasks.iter().map(|task| task.name.clone()).collect(),
    }
}

impl Tree {
    fn has_path(&self, path: &[StateId]) -> bool {
        let mut parent = None;
        path.iter().enumerate().all(|(depth, &state)| {
            let fits = match parent {
                None => depth == 0 && state == Tree::ROOT,
                Some(parent) => match &self.get(parent).kind {
                    Kind::Group { children, .. } => children.contains(&state),
                    Kind::Leaf => false,
                },
            };
            parent = Some(state);
            fits
        })
    }

    /// Whether a state may be active: its conditions hold, no veto rules it out, and a group has
    /// something open inside.
    fn open(&self, state: StateId, facts: &dyn Facts) -> bool {
        let found = self.get(state);
        let scored = found.parent.is_some_and(|parent| {
            matches!(
                self.get(parent).kind,
                Kind::Group {
                    pick: Pick::Best { .. },
                    ..
                }
            )
        });
        if scored {
            self.score(state, facts) > Score::ZERO
        } else {
            self.can_enter(state, facts)
        }
    }

    /// Whether its conditions hold and, for a group, whether something inside it is open.
    pub(super) fn can_enter(&self, state: StateId, facts: &dyn Facts) -> bool {
        let found = self.get(state);
        all_hold(&found.conditions, facts)
            && (matches!(found.kind, Kind::Leaf) || self.has_open(state, facts))
    }

    fn has_open(&self, group: StateId, facts: &dyn Facts) -> bool {
        match &self.get(group).kind {
            Kind::Leaf => false,
            Kind::Group { children, .. } => children.iter().any(|&c| self.open(c, facts)),
        }
    }

    fn choose(&self, group: StateId, now: Now) -> Option<StateId> {
        self.pick(group, now).map(|(best, _)| best)
    }

    /// The child to take, and whether it is worth trying: neither that child nor the one to take
    /// inside it is aside. Scores only take one that is not when nothing else is open.
    fn pick(&self, group: StateId, now: Now) -> Option<(StateId, bool)> {
        let Kind::Group { pick, children } = &self.get(group).kind else {
            return None;
        };
        let open = children
            .iter()
            .copied()
            .filter(|&c| self.open(c, now.facts));
        let worth = |child| {
            let inside = || self.pick(child, now).is_none_or(|(_, worth)| worth);
            !now.is_aside(child) && inside()
        };
        if *pick == Pick::First {
            return open.map(|child| (child, worth(child))).next();
        }
        let scored = |child| (child, self.score(child, now.facts));
        if now.aside.is_empty() {
            return first_best(open.map(scored)).map(|best| (best.0, true));
        }
        let open: Vec<_> = open.map(|child| (scored(child), worth(child))).collect();
        [true, false].into_iter().find_map(|worth| {
            let options = open.iter().filter(|option| option.1 == worth);
            first_best(options.map(|option| option.0)).map(|best| (best.0, worth))
        })
    }

    /// Extends a path downwards to a leaf. It stops at the root when nothing is open.
    fn descend(&self, mut path: Vec<StateId>, now: Now) -> Vec<StateId> {
        if path.is_empty() {
            path.push(Tree::ROOT);
        }
        while let Some(child) = path.last().and_then(|&end| self.choose(end, now)) {
            path.push(child);
        }
        path
    }

    /// The path a transition to `target` leads to, unless a state on the way is closed.
    fn path_to(&self, target: StateId, now: Now) -> Option<Vec<StateId>> {
        let path = self.way(target);
        path.iter()
            .all(|&s| self.open(s, now.facts))
            .then(|| self.descend(path, now))
    }

    /// What one step changes: an event comes first, then a condition that leads elsewhere. Then the
    /// state nearest to the root that finished, or that a better one beats, is replaced, and the
    /// states above it stay.
    fn change(&self, run: &mut Run, input: &Input) -> Change {
        self.release(run);
        self.set_aside(run, input);
        let aside = std::mem::take(&mut run.aside);
        let now = Now {
            facts: input.facts,
            aside: &aside,
        };
        let change = self.next(run, input, now);
        run.aside = aside;
        run.aside.retain(|(state, _)| !change.path.contains(state));
        change
    }

    fn next(&self, run: &mut Run, input: &Input, now: Now) -> Change {
        let mut live = self.live(run, now);
        let event = self.event(run, input, now);
        let (lead, _) = lead(run, &live);
        // The end of the state where a condition leads counts, whatever comes first.
        for condition in &mut live {
            let depth = run.path.iter().position(|&s| s == condition.target);
            condition.known.spent |= run.finished.iter().any(|&(d, _)| Some(d) == depth);
        }
        run.conditions = live.iter().map(|condition| condition.known).collect();
        if let Some((target, path)) = event {
            return lead_to(run, target, path, Cause::Event);
        }
        if let Some((target, path)) = lead {
            return lead_to(run, target, path, Cause::Condition);
        }

        let first = run.finished.first().copied();
        let below = first.map_or(run.path.len(), |(depth, _)| depth);
        let (next, keeps) = self::lead(run, &live);
        let beaten = (1..below).find(|&depth| self.beaten(run, depth, keeps, now));
        let follow = first.and_then(|(depth, status)| self.follow(run, depth, status, now));
        if let (Some((target, path)), Some((depth, _)), None) = (follow, first, beaten) {
            let mut change = lead_to(run, target, path, Cause::End);
            change.keep = change.keep.min(depth);
            return change;
        }
        // Another condition can lead, now that the first one is spent.
        if let Some((target, path)) = next {
            return lead_to(run, target, path, Cause::Condition);
        }
        let (stay, keep) = match (beaten, first) {
            (Some(depth), _) => (depth, depth),
            // It starts over with everything under it, even if chosen again. Nothing replaces the
            // root. If a condition names a state inside, the character goes back there.
            (None, Some((depth, _))) => (depth.max(keeps).max(1), depth),
            // The path only grows for a new character, or for one that found nothing open.
            (None, None) => (run.path.len(), run.path.len()),
        };
        Change {
            path: self.descend(run.path[..stay].to_vec(), now),
            keep,
            target: None,
        }
    }

    /// Scores leave a state alone until it finishes. A group without a task never does, so its
    /// protection ends when the state inside it finishes.
    fn release(&self, run: &mut Run) {
        for &(finished, _) in &run.finished {
            let around = (0..finished)
                .rev()
                .take_while(|&depth| self.get(run.path[depth]).tasks.is_empty());
            let last = around.last().unwrap_or(finished);
            for depths in [&mut run.held, &mut run.firm] {
                depths.retain(|depth| !(last..=finished).contains(depth));
            }
        }
    }

    /// Leaves a state that failed aside for a while, unless a transition says what to do.
    fn set_aside(&self, run: &mut Run, input: &Input) {
        run.aside.retain(|&(_, until)| until > input.now);
        let now = Now {
            facts: input.facts,
            aside: &[],
        };
        for &(depth, status) in &run.finished {
            if status == Status::Failed && self.follow(run, depth, status, now).is_none() {
                let state = run.path[depth];
                let until = Tick(input.now.0.saturating_add(self.get(state).retry_after));
                run.aside.retain(|&(aside, _)| aside != state);
                run.aside.push((state, until));
            }
        }
    }

    /// The active states, from the root down. A new character only has the root.
    fn active(run: &Run) -> &[StateId] {
        if run.path.is_empty() {
            &[Tree::ROOT]
        } else {
            &run.path
        }
    }

    /// Where an event leads, with the path down from there. The deepest state that handles an
    /// event decides alone. If it names an active state, it only holds that state. A closed target
    /// counts for nothing, active or not.
    fn event(&self, run: &mut Run, input: &Input, now: Now) -> Option<(StateId, Vec<StateId>)> {
        let mut handled = Vec::new();
        for &state in Tree::active(run).to_vec().iter().rev() {
            for transition in &self.get(state).transitions {
                let Trigger::Event(event) = &transition.on else {
                    continue;
                };
                if !input.events.contains(event) || handled.contains(&event) {
                    continue;
                }
                let target = transition.to;
                let Some(path) = self.path_to(target, now) else {
                    continue;
                };
                let Some(depth) = run.path.iter().position(|&s| s == target) else {
                    return Some((target, path));
                };
                handled.push(event);
                if run.finished.iter().all(|&(finished, _)| finished != depth) {
                    hold(&mut run.held, depth);
                    hold(&mut run.firm, depth);
                }
            }
        }
        None
    }

    /// The conditions on the active states that count or are spent, the nearest to the root first.
    fn live(&self, run: &Run, now: Now) -> Vec<Live> {
        let active = Tree::active(run).iter();
        active
            .flat_map(|&state| self.conditions_on(state, &run.conditions, now))
            .collect()
    }

    fn conditions_on(&self, state: StateId, known: &[Known], now: Now) -> Vec<Live> {
        let conditions = self.get(state).transitions.iter().filter_map(|transition| {
            let Trigger::When(all) = &transition.on else {
                return None;
            };
            Some((all, transition.to))
        });
        let mut live = Vec::new();
        for (index, (all, target)) in conditions.enumerate() {
            if !all_hold(all, now.facts) {
                continue;
            }
            let before = known.iter().find(|k| k.state == state && k.index == index);
            let spent = before.is_some_and(|known| known.spent);
            let path = self.path_to(target, now);
            if path.is_none() && !spent {
                continue;
            }
            live.push(Live {
                known: Known {
                    state,
                    index,
                    spent,
                },
                already: before.is_some(),
                target,
                path: path.unwrap_or_default(),
            });
        }
        live
    }

    /// Where the end of a state leads: by its transition, or by that of the nearest group around it.
    fn follow(
        &self,
        run: &Run,
        depth: usize,
        status: Status,
        now: Now,
    ) -> Option<(StateId, Vec<StateId>)> {
        run.path[..=depth]
            .iter()
            .rev()
            .flat_map(|&s| &self.get(s).transitions)
            .filter(|transition| transition.on.follows(status))
            .find_map(|transition| Some((transition.to, self.path_to(transition.to, now)?)))
    }

    /// Whether the state at this depth has closed or, unless something protects it, whether one
    /// beside it beats it and its bonus. `keeps`: how many states the conditions protect.
    fn beaten(&self, run: &Run, depth: usize, keeps: usize, now: Now) -> bool {
        let (parent, active) = (run.path[depth - 1], run.path[depth]);
        if !self.open(active, now.facts) {
            return true;
        }
        let Kind::Group {
            pick: Pick::Best { keep_bonus },
            ..
        } = self.get(parent).kind
        else {
            return false;
        };
        if depth < keeps || run.held.contains(&depth) {
            return false;
        }
        let Some((best, worth)) = self.pick(parent, now) else {
            return false;
        };
        // What failed inside has nothing else to try.
        let stuck = run.path[depth..].iter().any(|state| now.is_aside(*state))
            && self.pick(active, now).is_some_and(|(_, worth)| !worth);
        let score = |state| self.score(state, now.facts).get();
        (stuck && worth) || score(best) > score(active) + keep_bonus.get()
    }

    /// Updates what the character remembers of transitions, for the path that comes next.
    fn note(&self, run: &mut Run, change: &Change, facts: &dyn Facts) {
        let Change { path, keep, target } = change;
        if let Some((_, Cause::End)) = target {
            // The end of a state led out of the one that a condition names.
            for known in &mut run.conditions {
                let to = self.condition_target(*known);
                let depth = run.path.iter().position(|&s| Some(s) == to);
                known.spent |= depth.is_some_and(|depth| depth >= *keep);
            }
        }
        run.conditions
            .retain(|known| path[..(*keep).max(1)].contains(&known.state));
        // Those of the states that start now held already.
        let now = Now { facts, aside: &[] };
        for &state in &path[(*keep).max(1)..] {
            let live = self.conditions_on(state, &[], now);
            run.conditions
                .extend(live.into_iter().map(|condition| condition.known));
        }
        for depths in [&mut run.held, &mut run.firm] {
            depths.retain(|depth| depth < keep);
        }
        if let Some((target, cause)) = *target {
            for depth in (*keep..target).chain([target]) {
                hold(&mut run.held, depth);
                if cause != Cause::Condition {
                    hold(&mut run.firm, depth);
                }
            }
        }
    }

    fn condition_target(&self, known: Known) -> Option<StateId> {
        let transitions = self.get(known.state).transitions.iter();
        let mut conditions = transitions.filter(|t| matches!(t.on, Trigger::When(_)));
        conditions.nth(known.index).map(|transition| transition.to)
    }

    fn enter(&self, state: StateId, tasks: &mut dyn Tasks) {
        for task in &self.get(state).tasks {
            tasks.enter(task.id);
        }
    }

    fn apply(&self, run: &mut Run, change: Change, now: Tick, tasks: &mut dyn Tasks) {
        let Change { path, keep, .. } = change;
        if keep == run.path.len() && keep == path.len() {
            return;
        }
        for &state in run.path[keep..].iter().rev() {
            for task in self.get(state).tasks.iter().rev() {
                tasks.exit(task.id);
            }
        }
        for &state in &path[keep..] {
            self.enter(state, tasks);
        }
        run.path = path;
        run.since = now;
    }

    fn tick(&self, run: &mut Run, tasks: &mut dyn Tasks) {
        run.finished.clear();
        for (depth, &state) in run.path.iter().enumerate() {
            let found = self.get(state);
            let mut done = 0;
            let mut failed = false;
            for task in &found.tasks {
                match tasks.tick(task.id) {
                    Status::Running => {}
                    Status::Done => done += 1,
                    Status::Failed => failed = true,
                }
            }
            if failed {
                run.finished.push((depth, Status::Failed));
            } else if done > 0 && done == found.tasks.len() {
                run.finished.push((depth, Status::Done));
            }
        }
    }
}
