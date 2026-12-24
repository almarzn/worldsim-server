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

/// Where one character is. A new one has not started.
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
    /// Holds the states entered down to `target`, on top of those that stay active.
    fn to_target(run: &Run, path: Vec<StateId>, target: StateId, keep: usize) -> Self {
        let end = path.iter().position(|&s| s == target).map_or(0, |d| d + 1);
        let held = held_above(run, keep).chain(keep..end).collect();
        Change { path, keep, held }
    }
}

fn held_above(run: &Run, keep: usize) -> impl Iterator<Item = usize> {
    run.held.iter().copied().filter(move |&depth| depth < keep)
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
            let path = self.descend(vec![Tree::ROOT], input.facts);
            let change = Change {
                path,
                keep: 0,
                held: Vec::new(),
            };
            self.apply(run, change, input.now, tasks);
            run.entered = true;
        } else {
            if !run.entered {
                for task in run.path.iter().flat_map(|&s| &self.get(s).tasks) {
                    tasks.resume(task.id);
                }
                run.entered = true;
            }
            let change = self
                .transition(run, input)
                .or_else(|| self.choose_again(run, input.facts));
            if let Some(change) = change {
                self.apply(run, change, input.now, tasks);
            }
        }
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
        // A path only stops at a group when that group found no child, which failed it.
        let end_fits = path.last().is_none_or(|&end| {
            matches!(self.get(end).kind, Kind::Leaf)
                || saved.finished.last() == Some(&(path.len() - 1, Status::Failed))
        });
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

    /// Whether a state may be active: its conditions hold, and no veto rules it out.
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
        all_hold(&found.conditions, facts)
            && (!scored || self.score(state, facts) > super::Score::ZERO)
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

    /// Extends a path downwards until a leaf, or a group with no child to choose.
    fn descend(&self, mut path: Vec<StateId>, facts: &dyn Facts) -> Vec<StateId> {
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

    fn transition(&self, run: &Run, input: &Input) -> Option<Change> {
        let facts = input.facts;
        let upwards = |from: usize| run.path[..=from].iter().rev();

        for &state in upwards(run.path.len() - 1) {
            for transition in &self.get(state).transitions {
                let fires = match &transition.on {
                    Trigger::Event(event) => input.events.contains(event),
                    Trigger::When(all) => {
                        !run.path.contains(&transition.to) && all_hold(all, facts)
                    }
                    Trigger::Done | Trigger::Failed => false,
                };
                if fires && let Some(path) = self.path_to(transition.to, facts) {
                    let keep = common(&run.path, &path);
                    return Some(Change::to_target(run, path, transition.to, keep));
                }
            }
        }

        // A finished state and everything under it start over, even if chosen again.
        for &(depth, status) in run.finished.iter().rev() {
            for &state in upwards(depth) {
                for transition in &self.get(state).transitions {
                    let fires = matches!(
                        (&transition.on, status),
                        (Trigger::Done, Status::Done) | (Trigger::Failed, Status::Failed)
                    );
                    if fires && let Some(path) = self.path_to(transition.to, facts) {
                        let keep = common(&run.path, &path).min(depth);
                        return Some(Change::to_target(run, path, transition.to, keep));
                    }
                }
            }
        }
        None
    }

    /// Replaces the first state from the root that finished, or that a better one beats. The
    /// states above it still run, and stay.
    fn choose_again(&self, run: &Run, facts: &dyn Facts) -> Option<Change> {
        let finished = run.finished.first().map(|&(depth, _)| depth);
        let keep = (0..run.path.len())
            .find(|&depth| finished == Some(depth) || self.beaten(run, depth, facts))?;
        // Nothing replaces the root, so it only starts over.
        let above = run.path[..keep.max(1)].to_vec();
        Some(Change {
            path: self.descend(above, facts),
            keep,
            held: held_above(run, keep).collect(),
        })
    }

    /// Whether the state at this depth has closed, or a sibling beats it and its bonus. A state
    /// that a transition chose is only beaten when it closes.
    fn beaten(&self, run: &Run, depth: usize, facts: &dyn Facts) -> bool {
        let active = run.path[depth];
        let Some(parent) = self.get(active).parent else {
            return false;
        };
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
        !run.held.contains(&depth)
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
            let childless = depth + 1 == run.path.len() && matches!(found.kind, Kind::Group { .. });
            if failed || childless {
                run.finished.push((depth, Status::Failed));
            } else if done > 0 && done == found.tasks.len() {
                run.finished.push((depth, Status::Done));
            }
        }
    }
}
