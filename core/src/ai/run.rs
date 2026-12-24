use super::score::first_best;
use super::tree::{Kind, Pick, State, Trigger, all_hold};
use super::{Ai, Facts, Input, StateId, TaskId, Tree};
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

/// A [`Run`] as plain data, to hand a character over or to keep it in a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub place: Place,
    pub since: Tick,
    /// Results not yet acted on, each with the depth of its state.
    pub finished: Vec<(usize, Status)>,
    /// Depths of the states a transition chose.
    pub held: Vec<usize>,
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
    held: Vec<usize>,
}

impl Change {
    fn by_scores(path: Vec<StateId>, keep: usize, mut held: Vec<usize>) -> Self {
        held.retain(|&depth| depth < keep);
        Self { path, keep, held }
    }

    /// Also holds the states entered down to `target`, and `target` itself.
    fn by_transition(
        path: Vec<StateId>,
        target: StateId,
        keep: usize,
        mut held: Vec<usize>,
    ) -> Self {
        held.retain(|&depth| depth < keep);
        if let Some(target) = path.iter().position(|&s| s == target) {
            held.extend(keep..target);
            hold(&mut held, target);
        }
        Self { path, keep, held }
    }
}

/// What a transition says at one step.
enum Rule {
    /// To a state, by this path.
    Leads(StateId, Vec<StateId>),
    /// Stay in this many of the first states, because a condition names the last of them.
    Keeps(usize),
}

fn hold(held: &mut Vec<usize>, depth: usize) {
    if let Err(index) = held.binary_search(&depth) {
        held.insert(index, depth);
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
            && saved.held.windows(2).all(|w| w[0] < w[1]);
        let holds_fit = saved.held.iter().all(|&depth| depth < path.len());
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
            self.score(state, facts) > super::Score::ZERO
        } else {
            self.can_enter(state, facts)
        }
    }

    /// Whether its conditions hold and, for a group, whether something inside it is open.
    pub(super) fn can_enter(&self, state: StateId, facts: &dyn Facts) -> bool {
        let found = self.get(state);
        all_hold(&found.conditions, facts)
            && (matches!(found.kind, Kind::Leaf) || self.choose(state, facts).is_some())
    }

    fn choose(&self, group: StateId, facts: &dyn Facts) -> Option<StateId> {
        match &self.get(group).kind {
            Kind::Leaf => None,
            Kind::Group {
                pick: Pick::First,
                children,
            } => children.iter().copied().find(|&c| self.open(c, facts)),
            Kind::Group {
                pick: Pick::Best { .. },
                children,
            } => first_best(children.iter().map(|&c| (c, self.score(c, facts)))).map(|best| best.0),
        }
    }

    /// Extends a path downwards to a leaf. It stops at the root when nothing is open.
    fn descend(&self, mut path: Vec<StateId>, facts: &dyn Facts) -> Vec<StateId> {
        if path.is_empty() {
            path.push(Tree::ROOT);
        }
        while let Some(child) = path.last().and_then(|&end| self.choose(end, facts)) {
            path.push(child);
        }
        path
    }

    /// The path a transition to `target` leads to, unless a state on the way is closed.
    fn path_to(&self, target: StateId, facts: &dyn Facts) -> Option<Vec<StateId>> {
        let mut path = vec![target];
        let mut state = target;
        while let Some(parent) = self.get(state).parent {
            path.push(parent);
            state = parent;
        }
        path.reverse();
        path.iter()
            .all(|&s| self.open(s, facts))
            .then(|| self.descend(path, facts))
    }

    /// What one step changes. An event comes first, then a condition that leads elsewhere. Then the
    /// state nearest to the root that finished, or that a better one beats, is replaced, and the
    /// states above it stay.
    fn change(&self, run: &Run, input: &Input) -> Change {
        let facts = input.facts;
        let mut held = self.still_held(run);
        let rule = match self.event(run, input, &mut held) {
            Some((target, path)) => Rule::Leads(target, path),
            None => self.condition(run, facts),
        };
        let keeps = match rule {
            Rule::Leads(target, path) => {
                let keep = common(&run.path, &path);
                return Change::by_transition(path, target, keep, held);
            }
            Rule::Keeps(keeps) => keeps,
        };

        let first = run.finished.first();
        let below = first.map_or(run.path.len(), |&(depth, _)| depth);
        let beaten = (1..below).find(|&depth| {
            let compared = depth >= keeps && !held.contains(&depth);
            self.beaten(run, depth, compared, facts)
        });
        if let Some(keep) = beaten {
            let path = self.descend(run.path[..keep].to_vec(), facts);
            return Change::by_scores(path, keep, held);
        }
        if let Some(&(depth, status)) = first {
            return self.replace(run, depth, status, keeps, held, facts);
        }
        // The path only grows for a new character, or for one that found nothing open.
        let path = self.descend(run.path.clone(), facts);
        Change::by_scores(path, run.path.len(), held)
    }

    /// The states that scores still leave alone. A state is held until it finishes. A group
    /// without a task never does, so it is held until the state inside it finishes.
    fn still_held(&self, run: &Run) -> Vec<usize> {
        let mut held = run.held.clone();
        for &(finished, _) in &run.finished {
            let around = (0..finished)
                .rev()
                .take_while(|&depth| self.get(run.path[depth]).tasks.is_empty());
            let last = around.last().unwrap_or(finished);
            held.retain(|depth| !(last..=finished).contains(depth));
        }
        held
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
    fn event(
        &self,
        run: &Run,
        input: &Input,
        held: &mut Vec<usize>,
    ) -> Option<(StateId, Vec<StateId>)> {
        let mut handled = Vec::new();
        for &state in Tree::active(run).iter().rev() {
            for transition in &self.get(state).transitions {
                let Trigger::Event(event) = &transition.on else {
                    continue;
                };
                if !input.events.contains(event) || handled.contains(&event) {
                    continue;
                }
                let target = transition.to;
                let Some(path) = self.path_to(target, input.facts) else {
                    continue;
                };
                let Some(depth) = run.path.iter().position(|&s| s == target) else {
                    return Some((target, path));
                };
                handled.push(event);
                if run.finished.iter().all(|&(finished, _)| finished != depth) {
                    hold(held, depth);
                }
            }
        }
        None
    }

    /// Where a condition leads. The one nearest to the root wins as long as it holds. Once its
    /// target is active, the others can only lead inside that target, and only an event leaves it.
    fn condition(&self, run: &Run, facts: &dyn Facts) -> Rule {
        let mut keep = 0;
        for &state in Tree::active(run) {
            for transition in &self.get(state).transitions {
                let Trigger::When(all) = &transition.on else {
                    continue;
                };
                if !all_hold(all, facts) {
                    continue;
                }
                let target = transition.to;
                let Some(path) = self.path_to(target, facts) else {
                    continue;
                };
                if let Some(depth) = run.path.iter().position(|&s| s == target) {
                    keep = keep.max(depth + 1);
                } else if path.starts_with(&run.path[..keep]) {
                    return Rule::Leads(target, path);
                }
            }
        }
        Rule::Keeps(keep)
    }

    /// Replaces a finished state: by its transition or that of the nearest group around it, else by
    /// the best state under its parent. It starts over with everything under it, even if chosen
    /// again. Either way, the character ends up in the first `keeps` states.
    fn replace(
        &self,
        run: &Run,
        depth: usize,
        status: Status,
        keeps: usize,
        held: Vec<usize>,
        facts: &dyn Facts,
    ) -> Change {
        let transitions = run.path[..=depth]
            .iter()
            .rev()
            .flat_map(|&s| &self.get(s).transitions);
        let found = transitions
            .filter(|transition| {
                matches!(
                    (&transition.on, status),
                    (Trigger::Done, Status::Done) | (Trigger::Failed, Status::Failed)
                )
            })
            .find_map(|transition| {
                let target = transition.to;
                let path = self.path_to(target, facts)?;
                // A state around the last one to keep does not count, even if it leads back there.
                let around = run.path[..keeps.saturating_sub(1)].contains(&target);
                let stays = path.starts_with(&run.path[..keeps]) && !around;
                stays.then_some((target, path))
            });
        if let Some((target, path)) = found {
            let keep = common(&run.path, &path).min(depth);
            return Change::by_transition(path, target, keep, held);
        }
        // Nothing replaces the root, so it only starts over.
        let path = self.descend(run.path[..depth.max(keeps).max(1)].to_vec(), facts);
        Change::by_scores(path, depth, held)
    }

    /// Whether the state at this depth has closed or, if it is compared with the states beside it,
    /// whether one of them beats it and its bonus.
    fn beaten(&self, run: &Run, depth: usize, compared: bool, facts: &dyn Facts) -> bool {
        let (parent, active) = (run.path[depth - 1], run.path[depth]);
        if !self.open(active, facts) {
            return true;
        }
        let Kind::Group {
            pick: Pick::Best { keep_bonus },
            ..
        } = self.get(parent).kind
        else {
            return false;
        };
        compared
            && self.choose(parent, facts).is_some_and(|best| {
                self.score(best, facts).get() > self.score(active, facts).get() + keep_bonus.get()
            })
    }

    fn enter(&self, state: StateId, tasks: &mut dyn Tasks) {
        for task in &self.get(state).tasks {
            tasks.enter(task.id);
        }
    }

    fn apply(&self, run: &mut Run, change: Change, now: Tick, tasks: &mut dyn Tasks) {
        let Change { path, keep, held } = change;
        run.held = held;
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
