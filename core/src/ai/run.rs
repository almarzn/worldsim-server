use super::score::first_best;
use super::tree::{Kind, Pick, State, Trigger, all_hold};
use super::{Ai, Condition, Facts, Input, Score, StateId, TaskId, Tree};
use crate::{TICKS_PER_SECOND, Tick};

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
    /// Depths of the states where an event or the end of a state led. Scores leave them alone, and
    /// the conditions that counted already wait for them.
    pub(crate) held: Vec<usize>,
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

/// A condition that leads somewhere, from the tick when it starts to hold until it has stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Known {
    state: StateId,
    /// Its place among the transitions of `state`.
    index: usize,
    target: StateId,
    turn: Turn,
    /// The last tick when it held.
    held: Tick,
}

/// What became of a condition since it started to hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// It leads to its state, or the character is there.
    Ready,
    /// The end of its state led on. This is the depth of the state where that sequence is now.
    Serving(usize),
    /// Its sequence is done.
    Spent,
}

/// A [`Run`] as plain data, to hand a character over or to keep it in a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub place: Place,
    pub since: Tick,
    /// Results not yet acted on, each with the depth of its state.
    pub finished: Vec<(usize, Status)>,
    /// Depths of the states where an event or the end of a state led.
    pub held: Vec<usize>,
    pub conditions: Vec<SavedCondition>,
    /// The states that failed, and until when scores leave them aside.
    pub aside: Vec<(String, Tick)>,
}

/// A condition that leads somewhere, and that has not stopped. If the next server does not know it,
/// it starts again when it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedCondition {
    /// The state it is written on, and the one it leads to.
    pub state: String,
    pub target: String,
    /// Its place among those written on `state` that lead to `target`.
    pub nth: usize,
    pub turn: Turn,
    /// The last tick when it held.
    pub held: Tick,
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

/// A condition on an active state, at this step.
struct Live {
    known: Known,
    /// Whether it counted at the last step already.
    already: bool,
    /// Whether it holds now. If not, it did a moment ago.
    holds: bool,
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

/// Whether a condition still counts, some time after it last held.
fn lingers(known: &Known, tick: Tick) -> bool {
    tick.0.saturating_sub(known.held.0) <= Tree::LINGER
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
        if !self.fits(run) {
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
        self.note(run, &change, input);
        self.apply(run, change, input.now, tasks);
        self.tick(run, tasks);
    }

    fn save(&self, run: &Run) -> Saved {
        // A run of another tree starts over, so it is saved as a new one.
        let new = Run::default();
        let run = if self.fits(run) { run } else { &new };
        Saved {
            place: Place::States(run.path.iter().map(|&s| saved(self.get(s))).collect()),
            since: run.since,
            finished: run.finished.clone(),
            held: run.held.clone(),
            conditions: run
                .conditions
                .iter()
                .map(|known| {
                    let (state, target, nth) = self.name_of(known);
                    SavedCondition {
                        state: state.to_owned(),
                        target: target.to_owned(),
                        nth,
                        turn: known.turn,
                        held: known.held,
                    }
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
            && saved.held.windows(2).all(|w| w[0] < w[1]);
        let holds_fit = saved.held.iter().all(|&depth| depth < path.len())
            && saved.conditions.iter().all(|known| known.turn.fits(&path));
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
            conditions: saved
                .conditions
                .iter()
                .filter_map(|known| self.find_condition(known))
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

impl Turn {
    fn fits(self, path: &[StateId]) -> bool {
        !matches!(self, Turn::Serving(depth) if depth >= path.len())
    }
}

impl Tree {
    /// How long a condition still counts after it stopped holding, in ticks. A fact that goes back
    /// and forth around its limit does not start it again.
    pub const LINGER: u64 = TICKS_PER_SECOND;

    /// Whether a run is one of this tree, as far as the tree can tell.
    fn fits(&self, run: &Run) -> bool {
        self.has_path(&run.path)
            && run.aside.iter().all(|&(state, _)| self.has(state))
            && run.conditions.iter().all(|known| {
                self.has(known.state)
                    && self
                        .conditions(known.state)
                        .any(|(index, _, target)| (index, target) == (known.index, known.target))
                    && known.turn.fits(&run.path)
            })
    }

    /// The conditions on a state that lead somewhere, each with its place and its target.
    fn conditions(&self, state: StateId) -> impl Iterator<Item = (usize, &[Condition], StateId)> {
        let transitions = self.get(state).transitions.iter().enumerate();
        transitions.filter_map(|(index, transition)| match &transition.on {
            Trigger::When(all) => Some((index, all.as_slice(), transition.to)),
            Trigger::Done | Trigger::Failed | Trigger::Event(_) => None,
        })
    }

    fn is_known(run: &Run, state: StateId, index: usize) -> bool {
        let mut known = run.conditions.iter();
        known.any(|known| known.state == state && known.index == index)
    }

    /// How a save names a condition. Its place alone would change with each one added before it.
    fn name_of(&self, known: &Known) -> (&str, &str, usize) {
        let same = self.conditions(known.state);
        let before = same.filter(|&(index, _, to)| to == known.target && index < known.index);
        let target = &self.get(known.target).name;
        (&self.get(known.state).name, target, before.count())
    }

    fn find_condition(&self, saved: &SavedCondition) -> Option<Known> {
        let (state, target) = (self.state(&saved.state)?, self.state(&saved.target)?);
        let mut same = self.conditions(state).filter(|&(.., to)| to == target);
        let (index, ..) = same.nth(saved.nth)?;
        Some(Known {
            state,
            index,
            target,
            turn: saved.turn,
            held: saved.held,
        })
    }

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

    /// The child to take, and whether it is worth trying. One that is not is only taken when nothing
    /// else is open.
    fn pick(&self, group: StateId, now: Now) -> Option<(StateId, bool)> {
        let Kind::Group { pick, children } = &self.get(group).kind else {
            return None;
        };
        let open = children
            .iter()
            .copied()
            .filter(|&c| self.open(c, now.facts));
        let best = |options: &mut dyn Iterator<Item = StateId>| match pick {
            Pick::First => options.next(),
            Pick::Best { .. } => {
                first_best(options.map(|child| (child, self.score(child, now.facts))))
                    .map(|best| best.0)
            }
        };
        if now.aside.is_empty() {
            return best(&mut { open }).map(|child| (child, true));
        }
        let (worth, others): (Vec<_>, Vec<_>) = open.partition(|&child| self.worth(child, now));
        let worth = best(&mut worth.into_iter()).map(|child| (child, true));
        worth.or_else(|| best(&mut others.into_iter()).map(|child| (child, false)))
    }

    /// Whether a state is worth trying: it is not aside, and neither is all that it could try
    /// inside.
    fn worth(&self, state: StateId, now: Now) -> bool {
        now.aside.is_empty()
            || !now.is_aside(state) && self.pick(state, now).is_none_or(|(_, worth)| worth)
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

    /// Whether a transition can lead to this state: no state on the way is closed.
    fn is_open(&self, target: StateId, facts: &dyn Facts) -> bool {
        self.up(target).all(|s| self.open(s, facts))
    }

    /// The path a transition to `target` leads to, if one can.
    fn path_to(&self, target: StateId, now: Now) -> Option<Vec<StateId>> {
        self.is_open(target, now.facts)
            .then(|| self.descend(self.way(target), now))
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
        let mut live = self.live(run, input.now, now);
        let freed = self.forget_stopped(run, &live, input.now, now);
        let event = self.event(run, input, now);
        let (first_lead, first_keeps) = self.lead(run, &live, now);
        for condition in &mut live {
            condition.known.turn = self.turn_after_end(run, condition.known, now);
        }
        for index in 0..run.conditions.len() {
            run.conditions[index].turn = self.turn_after_end(run, run.conditions[index], now);
        }
        if let Some((target, path)) = event {
            return lead_to(run, target, path, Cause::Event);
        }
        if let Some((target, path)) = first_lead {
            return lead_to(run, target, path, Cause::Condition);
        }

        let first = run.finished.first().copied();
        let below = first.map_or(run.path.len(), |(depth, _)| depth);
        // Another condition can lead once the end of a state has changed whose turn it is.
        let (next, keeps) = if first.is_some() {
            self.lead(run, &live, now)
        } else {
            (None, first_keeps)
        };
        let beaten = (1..below).find(|&depth| {
            let free = depth >= keeps && !run.held.contains(&depth);
            self.beaten(run, depth, free, freed.contains(&depth), now)
        });
        let follow = first.and_then(|(depth, status)| self.follow(run, depth, status, now));
        if let (Some((target, path)), Some((depth, _)), None) = (follow, first, beaten) {
            let mut change = lead_to(run, target, path, Cause::End);
            change.keep = change.keep.min(depth);
            return change;
        }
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
            run.held.retain(|depth| !(last..=finished).contains(depth));
        }
    }

    /// Leaves a state that failed aside for a while, unless a transition says what to do. If it was in
    /// the sequence of a condition, the state where that sequence starts is left aside as well.
    fn set_aside(&self, run: &mut Run, input: &Input) {
        run.aside.retain(|&(_, until)| until > input.now);
        let now = Now {
            facts: input.facts,
            aside: &[],
        };
        for &(depth, status) in &run.finished {
            if status != Status::Failed || self.follow(run, depth, status, now).is_some() {
                continue;
            }
            let failed = run.path[depth];
            let until = Tick(input.now.0.saturating_add(self.get(failed).retry_after));
            let mut aside = |state| {
                run.aside.retain(|&(known, _)| known != state);
                run.aside.push((state, until));
            };
            aside(failed);
            for known in &run.conditions {
                if matches!(known.turn, Turn::Serving(start) if start <= depth) {
                    aside(known.target);
                }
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
                }
            }
        }
        None
    }

    /// The conditions on the active states that count, the nearest to the root first.
    fn live(&self, run: &Run, tick: Tick, now: Now) -> Vec<Live> {
        let mut live = Vec::new();
        for &state in Tree::active(run) {
            for (index, all, target) in self.conditions(state) {
                let before = run.conditions.iter();
                let before = before
                    .copied()
                    .find(|known| known.state == state && known.index == index)
                    .filter(|known| lingers(known, tick));
                let holds = all_hold(all, now.facts);
                let known = match before {
                    Some(known) => known,
                    None if holds && self.is_open(target, now.facts) => Known {
                        state,
                        index,
                        target,
                        turn: Turn::Ready,
                        held: tick,
                    },
                    None => continue,
                };
                live.push(Live {
                    known,
                    already: before.is_some(),
                    holds,
                });
            }
        }
        live
    }

    /// Where the conditions lead, if they do, and how many of the first states they protect.
    ///
    /// The one nearest to the root wins. Once its target is active, the others can only lead inside
    /// that target. One that counted already does not end a state where an event or an end led: it
    /// waits, and so do those that it hides.
    fn lead(&self, run: &Run, live: &[Live], now: Now) -> (Option<(StateId, Vec<StateId>)>, usize) {
        let busy = run.held.last().map_or(0, |depth| depth + 1);
        let (mut lead, mut inside, mut keeps) = (None, 0, 0);
        for condition in live {
            let target = condition.known.target;
            let active = run.path.iter().position(|&s| s == target);
            // The path of each condition is the slow part, so only those that can lead have one.
            let can_lead = condition.holds && lead.is_none();
            if condition.known.turn != Turn::Ready
                || active.is_none() && !can_lead
                || !self.is_worth_leading_to(target, now)
            {
                continue;
            }
            if let Some(depth) = active {
                inside = inside.max(depth + 1);
                keeps = keeps.max(depth + 1);
                continue;
            }
            let path = self.descend(self.way(target), now);
            if !path.starts_with(&run.path[..inside]) {
                continue;
            }
            if condition.already && !path.starts_with(&run.path[..busy]) {
                inside = inside.max(busy);
            } else {
                lead = Some((target, path));
            }
        }
        (lead, keeps)
    }

    /// Whether a condition can lead there: no state on the way is closed or aside, and there is
    /// something worth trying inside.
    fn is_worth_leading_to(&self, target: StateId, now: Now) -> bool {
        let mut way = self.up(target);
        way.all(|s| self.open(s, now.facts) && !now.is_aside(s)) && self.worth(target, now)
    }

    /// Keeps the conditions that have not stopped, even those of a state that is not active any
    /// more, and adds those that start. Returns the depths of the states that the others kept, where
    /// the group chooses again as if it started.
    fn forget_stopped(&self, run: &mut Run, live: &[Live], tick: Tick, now: Now) -> Vec<usize> {
        let mut freed = Vec::new();
        let mut conditions = std::mem::take(&mut run.conditions);
        conditions.retain_mut(|known| {
            let Trigger::When(all) = &self.get(known.state).transitions[known.index].on else {
                return false;
            };
            // A closed target counts for nothing, but a condition that had its turn keeps it.
            let counts = known.turn != Turn::Ready || self.is_open(known.target, now.facts);
            if counts && all_hold(all, now.facts) && lingers(known, tick) {
                known.held = tick;
            }
            let stays = lingers(known, tick);
            let depth = |state| run.path.iter().position(|&s| s == state);
            if let (false, Turn::Ready, Some(from), Some(to)) =
                (stays, known.turn, depth(known.state), depth(known.target))
            {
                freed.extend(from + 1..=to);
            }
            stays
        });
        let new = live.iter().filter(|condition| !condition.already);
        conditions.extend(new.map(|condition| condition.known));
        run.conditions = conditions;
        freed
    }

    /// What becomes of a condition when its state, or the sequence that it started, finishes. If a
    /// transition follows, [`Tree::note`] sees where the character goes.
    fn turn_after_end(&self, run: &Run, known: Known, now: Now) -> Turn {
        let depth = match known.turn {
            Turn::Ready => run.path.iter().position(|&s| s == known.target),
            Turn::Serving(depth) => Some(depth),
            Turn::Spent => None,
        };
        let end = run.finished.iter().find(|end| Some(end.0) == depth);
        match end {
            Some(&(depth, status)) if self.follow(run, depth, status, now).is_none() => {
                match status {
                    Status::Failed => Turn::Ready,
                    Status::Done | Status::Running => Turn::Spent,
                }
            }
            _ => known.turn,
        }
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

    /// Whether the state at this depth has closed, or one beside it takes its place. `free`: nothing
    /// protects it from scores. `freed`: the condition that kept it has just stopped.
    fn beaten(&self, run: &Run, depth: usize, free: bool, freed: bool, now: Now) -> bool {
        let (parent, active) = (run.path[depth - 1], run.path[depth]);
        if !self.open(active, now.facts) {
            return true;
        }
        let failed_inside = run.path[depth..].iter().any(|&state| now.is_aside(state));
        if !free && !failed_inside {
            return false;
        }
        let Some((best, worth)) = self.pick(parent, now) else {
            return false;
        };
        // What failed inside has nothing else to try, so the group gives way as if it had failed.
        if worth && failed_inside && !self.worth(active, now) {
            return true;
        }
        let score = |state| self.score(state, now.facts).get();
        let better = match self.get(parent).kind {
            Kind::Group {
                pick: Pick::Best { keep_bonus },
                ..
            } => score(best) > score(active) + keep_bonus.get(),
            Kind::Group { .. } | Kind::Leaf => false,
        };
        free && (better || freed && best != active)
    }

    /// Updates what the character remembers of transitions, for the path that comes next.
    fn note(&self, run: &mut Run, change: &Change, input: &Input) {
        let Change { path, keep, target } = change;
        for index in 0..run.conditions.len() {
            let known = run.conditions[index];
            let depth = match known.turn {
                Turn::Ready => run.path.iter().position(|&s| s == known.target),
                Turn::Serving(depth) => Some(depth),
                Turn::Spent => None,
            };
            if depth.is_none_or(|depth| depth < *keep) {
                continue;
            }
            let again = path.contains(&known.target)
                || run.aside.iter().any(|&(state, _)| state == known.target);
            run.conditions[index].turn = match (target, known.turn) {
                // The sequence goes on.
                (Some((depth, Cause::End)), _) => Turn::Serving(*depth),
                // Scores ended it, and it did not fail.
                (None, Turn::Serving(_)) if !again => Turn::Spent,
                // Something cut it, or it failed: it starts again later.
                _ => Turn::Ready,
            };
        }
        // The conditions of the states that start now count already.
        let now = Now {
            facts: input.facts,
            aside: &[],
        };
        for &state in &path[(*keep).max(1)..] {
            for (index, all, target) in self.conditions(state) {
                let new = !Tree::is_known(run, state, index);
                if new && all_hold(all, now.facts) && self.is_open(target, now.facts) {
                    run.conditions.push(Known {
                        state,
                        index,
                        target,
                        turn: Turn::Ready,
                        held: input.now,
                    });
                }
            }
        }
        run.held.retain(|depth| depth < keep);
        if let Some((target, Cause::Event | Cause::End)) = *target {
            for depth in (*keep..target).chain([target]) {
                hold(&mut run.held, depth);
            }
        }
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
