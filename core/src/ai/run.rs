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
    /// What the character is busy with.
    pub(crate) errands: Vec<Errand>,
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

/// Where a transition led the character. It goes on when the end of a state leads further, until
/// the whole sequence is done or until its condition stops. Meanwhile scores leave alone all the
/// states from the one with the transition down to `stage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Errand {
    /// The condition that led. `None` for an event, or for the end of a state that scores chose.
    why: Option<ConditionId>,
    /// The depth of the state with the transition.
    owner: usize,
    /// The first depth that it entered. Once it is over, the groups choose again from there down to
    /// `stage`, unless another errand keeps the character in them. They then choose after that one.
    entered: usize,
    /// The depth of the state where it is now.
    stage: usize,
    /// The states that it went through, unless it has a condition. When it comes back to one of
    /// them, it is over.
    been: Vec<StateId>,
}

impl Errand {
    fn protects(&self, depth: usize) -> bool {
        self.owner < depth && depth <= self.stage
    }

    /// The depths where the groups choose again once it is over.
    fn led(&self) -> impl Iterator<Item = usize> + use<> {
        self.entered..=self.stage
    }

    /// It is inside the state at this depth, and does not come from there. The end of that state
    /// waits for it. There is nothing above the root, which waits for all.
    fn crosses(&self, depth: usize) -> bool {
        (self.owner < depth || depth == 0) && depth < self.stage
    }
}

/// A condition that leads somewhere: the state it is written on, and its place among the
/// transitions of that state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ConditionId {
    state: StateId,
    index: usize,
}

/// A condition that leads somewhere, from the tick when it starts to hold until it has stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Known {
    id: ConditionId,
    target: StateId,
    /// Its sequence is done, so it does not lead any more.
    spent: bool,
    /// The last tick when it held.
    held: Tick,
}

/// A [`Run`] as plain data, to hand a character over or to keep it in a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub place: Place,
    pub since: Tick,
    /// Results not yet acted on, each with the depth of its state.
    pub finished: Vec<(usize, Status)>,
    /// What the character is busy with.
    pub errands: Vec<SavedErrand>,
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
    /// Whether its sequence is done.
    pub spent: bool,
    /// The last tick when it held.
    pub held: Tick,
}

/// Where a transition led the character, and what that protects from scores. Depths count from the
/// root, which is 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedErrand {
    /// The place in [`Saved::conditions`] of the condition that led. `None` for an event, or for the
    /// end of a state that scores chose.
    pub why: Option<usize>,
    /// The depth of the state with the transition.
    pub owner: usize,
    /// The depth from which the AI chooses again once it is over.
    pub entered: usize,
    /// The depth of the state where it is now.
    pub stage: usize,
    /// The states that it went through, if it has no condition.
    pub been: Vec<String>,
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
    errands: Vec<Errand>,
}

/// A transition to a state that is not active.
struct Lead {
    why: Option<ConditionId>,
    /// The depth of the state with the transition.
    owner: usize,
    target: StateId,
    /// How many of the first states stay active.
    keep: usize,
}

/// The first state from the root that finished, and whose end does not wait.
struct End {
    depth: usize,
    /// Whether the conditions of the errands that it finishes have had their turn: it is done, or a
    /// transition says what to do after the failure.
    served: bool,
    /// Where it leads, if it does.
    follow: Option<(StateId, Vec<StateId>)>,
    /// The errands, by their place in [`Run::errands`], that it finishes.
    over: Vec<usize>,
}

impl End {
    fn is_over(end: Option<&End>, place: usize) -> bool {
        end.is_some_and(|end| end.over.contains(&place))
    }
}

/// What a choice depends on.
#[derive(Clone, Copy)]
struct Now<'a> {
    tick: Tick,
    facts: &'a dyn Facts,
    aside: &'a [(StateId, Tick)],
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
            errands: run
                .errands
                .iter()
                .map(|e| self.save_errand(run, e))
                .collect(),
            conditions: run
                .conditions
                .iter()
                .map(|known| self.save_condition(known))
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
        let depths_in_order = saved.finished.windows(2).all(|w| w[0].0 < w[1].0);
        let results_fit = saved
            .finished
            .iter()
            .all(|&(depth, status)| depth < path.len() && status != Status::Running);
        // Only the root stays active with nothing open inside.
        let end_fits = path.len() <= 1 || matches!(self.get(path[path.len() - 1]).kind, Kind::Leaf);
        if !(depths_in_order && results_fit && end_fits) {
            return Err(refused());
        }
        let conditions: Vec<_> = saved
            .conditions
            .iter()
            .map(|known| self.find_condition(known))
            .collect();
        let run = Run {
            path,
            since: saved.since,
            finished: saved.finished.clone(),
            errands: saved
                .errands
                .iter()
                .map(|errand| self.find_errand(errand, &conditions))
                .collect::<Option<_>>()
                .ok_or_else(refused)?,
            conditions: conditions.into_iter().flatten().collect(),
            aside: saved
                .aside
                .iter()
                .filter_map(|(state, until)| Some((self.state(state)?, *until)))
                .collect(),
            entered: false,
        };
        if self.fits(&run) {
            Ok(run)
        } else {
            Err(refused())
        }
    }
}

fn saved(state: &State) -> SavedState {
    SavedState {
        name: state.name.clone(),
        tasks: state.tasks.iter().map(|task| task.name.clone()).collect(),
    }
}

impl Tree {
    /// How long a condition still counts after it stopped holding, in ticks. A fact that goes back
    /// and forth around its limit does not start it again.
    pub const LINGER: u64 = TICKS_PER_SECOND;

    /// Whether a run is one of this tree, as far as the tree can tell.
    fn fits(&self, run: &Run) -> bool {
        let known = |known: &Known| {
            self.has(known.id.state)
                && self
                    .conditions(known.id.state)
                    .any(|(index, _, target)| (index, target) == (known.id.index, known.target))
        };
        let errand = |errand: &Errand| {
            errand.owner < errand.stage
                && (1..=errand.stage + 1).contains(&errand.entered)
                && errand.stage < run.path.len()
                && errand.been.iter().all(|&state| self.has(state))
                && errand.why.is_none_or(|why| {
                    run.conditions.iter().any(|known| known.id == why)
                        && run.errands.iter().filter(|e| e.why == Some(why)).count() == 1
                })
        };
        self.has_path(&run.path)
            && run.aside.iter().all(|&(state, _)| self.has(state))
            && run.conditions.iter().all(known)
            && run.errands.iter().all(errand)
    }

    /// The conditions on a state that lead somewhere, each with its place and its target.
    fn conditions(&self, state: StateId) -> impl Iterator<Item = (usize, &[Condition], StateId)> {
        let transitions = self.get(state).transitions.iter().enumerate();
        transitions.filter_map(|(index, transition)| match &transition.on {
            Trigger::When(all) => Some((index, all.as_slice(), transition.to)),
            Trigger::Done | Trigger::Failed | Trigger::Event(_) => None,
        })
    }

    /// Its place among the transitions would change with each one added before it, so a save names
    /// its target.
    fn save_condition(&self, known: &Known) -> SavedCondition {
        let ConditionId { state, index } = known.id;
        let same = self.conditions(state);
        let before = same.filter(|&(other, _, to)| to == known.target && other < index);
        SavedCondition {
            state: self.get(state).name.clone(),
            target: self.get(known.target).name.clone(),
            nth: before.count(),
            spent: known.spent,
            held: known.held,
        }
    }

    fn find_condition(&self, saved: &SavedCondition) -> Option<Known> {
        let (state, target) = (self.state(&saved.state)?, self.state(&saved.target)?);
        let mut same = self.conditions(state).filter(|&(.., to)| to == target);
        let (index, ..) = same.nth(saved.nth)?;
        Some(Known {
            id: ConditionId { state, index },
            target,
            spent: saved.spent,
            held: saved.held,
        })
    }

    fn save_errand(&self, run: &Run, errand: &Errand) -> SavedErrand {
        let place = |why| run.conditions.iter().position(|known| known.id == why);
        let names = errand
            .been
            .iter()
            .map(|&state| self.get(state).name.clone());
        SavedErrand {
            why: errand.why.and_then(place),
            owner: errand.owner,
            entered: errand.entered,
            stage: errand.stage,
            been: names.collect(),
        }
    }

    /// `None` if its condition is unknown here: without it, nothing would tell when it is over.
    fn find_errand(&self, saved: &SavedErrand, conditions: &[Option<Known>]) -> Option<Errand> {
        let why = match saved.why {
            Some(place) => Some((*conditions.get(place)?)?.id),
            None => None,
        };
        Some(Errand {
            why,
            owner: saved.owner,
            entered: saved.entered,
            stage: saved.stage,
            been: saved
                .been
                .iter()
                .filter_map(|name| self.state(name))
                .collect(),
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

    /// What one step changes. An event comes first, then a condition that leads elsewhere. Then the
    /// state nearest to the root that finished, or that a better one beats, is replaced, and the
    /// states above it stay.
    fn change(&self, run: &mut Run, input: &Input) -> Change {
        let freed = self.forget_stopped(run, input);
        let event = self.event(run, input);
        self.set_aside(run, input);
        let aside = std::mem::take(&mut run.aside);
        let now = Now {
            tick: input.now,
            facts: input.facts,
            aside: &aside,
        };
        let change = match event {
            Some(lead) => {
                let end = self.end(run, now);
                self.lead_to(run, &lead, end.as_ref(), &freed, now)
            }
            None => self.next(run, input, now, &freed),
        };
        self.start_inside(run, &change, input);
        run.aside = aside;
        run.aside.retain(|(state, _)| !change.path.contains(state));
        change
    }

    /// The step without an event that leads elsewhere. `freed`: the depths where a condition that
    /// has just stopped had led.
    fn next(&self, run: &mut Run, input: &Input, now: Now, freed: &[usize]) -> Change {
        let old = run.conditions.len();
        for depth in 0..Tree::active(run).len() {
            self.start(run, Tree::active(run)[depth], input);
        }
        self.attach(run, now);

        let end = self.end(run, now);
        let limit = end.as_ref().map_or(run.path.len(), |end| end.depth);
        let beaten = self.first_beaten(run, end.as_ref(), limit, freed, now);
        let errands = run.errands.iter().enumerate();
        let busy: Vec<_> = errands
            .filter(|&(place, _)| !End::is_over(end.as_ref(), place))
            .map(|(_, errand)| errand)
            .filter(|errand| beaten.is_none_or(|depth| errand.stage < depth))
            // What is inside a state that ends does not go on.
            .filter(|errand| end.as_ref().is_none_or(|end| errand.stage <= end.depth))
            .collect();
        if let Some(lead) = self.lead(run, old, &busy, beaten.unwrap_or(limit), end.as_ref(), now) {
            return self.lead_to(run, &lead, end.as_ref(), freed, now);
        }

        if beaten.is_none()
            && let Some(End {
                depth,
                follow: Some((target, path)),
                ..
            }) = end
        {
            return Tree::follow_to(run, depth, target, path, freed);
        }
        let (stay, keep) = match (beaten, &end) {
            (Some(depth), _) => (depth, depth),
            // It starts over with everything under it, even if chosen again. Nothing replaces the
            // root.
            (None, Some(end)) => (end.depth.max(1), end.depth),
            // The path only grows for a new character, or for one that found nothing open.
            (None, None) => (run.path.len(), run.path.len()),
        };
        let (mut errands, gone) = Tree::keep_errands(run, end.as_ref(), |errand, over| {
            !over && errand.stage < keep
        });
        // Where another errand keeps the character, the group chooses once that one is over.
        for errand in &mut errands {
            let owed = freed
                .iter()
                .copied()
                .chain(gone.iter().flat_map(Errand::led));
            let kept = owed.filter(|&depth| errand.protects(depth)).min();
            errand.entered = errand.entered.min(kept.unwrap_or(usize::MAX));
        }
        Change {
            path: self.descend(run.path[..stay].to_vec(), now),
            keep,
            errands,
        }
    }

    /// The depth of the first state above `limit` that has closed, or that a better one replaces.
    /// When a state ends, so do the errands that are there or inside. The groups that these had
    /// entered further up choose again, so a state above can give way in turn.
    fn first_beaten(
        &self,
        run: &Run,
        end: Option<&End>,
        limit: usize,
        freed: &[usize],
        now: Now,
    ) -> Option<usize> {
        let mut beaten = None;
        let mut ends = match end {
            Some(End { follow: None, .. }) => limit,
            _ => run.path.len(),
        };
        loop {
            let (gone, going): (Vec<_>, Vec<_>) = run
                .errands
                .iter()
                .enumerate()
                .partition(|&(place, errand)| End::is_over(end, place) || errand.stage >= ends);
            let found = (1..limit.min(ends)).find(|&depth| {
                let free = !going.iter().any(|(_, errand)| errand.protects(depth));
                let mut led = gone.iter().flat_map(|(_, errand)| errand.led());
                let again = freed.contains(&depth) || led.any(|led| led == depth);
                self.beaten(run, depth, free, again, now)
            });
            let Some(depth) = found else {
                return beaten;
            };
            beaten = Some(depth);
            ends = depth;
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

    fn depth(run: &Run, state: StateId) -> Option<usize> {
        Tree::active(run).iter().position(|&active| active == state)
    }

    /// Keeps the conditions that have not stopped, even those of a state that is not active any
    /// more. The errands of the others are over. Returns the depths that these had entered, where
    /// the group chooses again as if it started.
    fn forget_stopped(&self, run: &mut Run, input: &Input) -> Vec<usize> {
        let errands = &run.errands;
        run.conditions.retain_mut(|known| {
            let Trigger::When(all) = &self.get(known.id.state).transitions[known.id.index].on
            else {
                return false;
            };
            // A closed target counts for nothing, unless the condition has led already.
            if lingers(known, input.now)
                && all_hold(all, input.facts)
                && (known.spent
                    || errands.iter().any(|errand| errand.why == Some(known.id))
                    || self.is_open(known.target, input.facts))
            {
                known.held = input.now;
            }
            lingers(known, input.now)
        });
        let mut freed = Vec::new();
        let conditions = &run.conditions;
        run.errands.retain(|errand| {
            let stays = |why| conditions.iter().any(|known| known.id == why);
            let stays = errand.why.is_none_or(stays);
            if !stays {
                freed.extend(errand.entered..=errand.stage);
            }
            stays
        });
        freed
    }

    /// Notes the conditions on a state that start to hold.
    fn start(&self, run: &mut Run, state: StateId, input: &Input) {
        for (index, all, target) in self.conditions(state) {
            let id = ConditionId { state, index };
            if run.conditions.iter().all(|known| known.id != id)
                && all_hold(all, input.facts)
                && self.is_open(target, input.facts)
            {
                run.conditions.push(Known {
                    id,
                    target,
                    spent: false,
                    held: input.now,
                });
            }
        }
    }

    /// The conditions of the states that start now count already at the next step.
    fn start_inside(&self, run: &mut Run, change: &Change, input: &Input) {
        for &state in &change.path[change.keep.max(1)..] {
            self.start(run, state, input);
        }
    }

    /// Where an event leads. The deepest state that
    /// handles an event decides alone. A closed target counts for nothing, active or not. If the
    /// target is active, the character is busy there from now on, unless it was already.
    fn event(&self, run: &mut Run, input: &Input) -> Option<Lead> {
        let mut handled = Vec::new();
        for owner in (0..Tree::active(run).len()).rev() {
            for transition in &self.get(Tree::active(run)[owner]).transitions {
                let Trigger::Event(event) = &transition.on else {
                    continue;
                };
                let target = transition.to;
                if !input.events.contains(event)
                    || handled.contains(&event)
                    || !self.is_open(target, input.facts)
                {
                    continue;
                }
                let Some(stage) = run.path.iter().position(|&s| s == target) else {
                    return Some(Lead {
                        why: None,
                        owner,
                        target,
                        keep: common(&run.path, &self.way(target)),
                    });
                };
                handled.push(event);
                if run.errands.iter().all(|errand| !errand.protects(stage)) {
                    let errand = Tree::stay(run, None, owner, stage);
                    run.errands.extend(errand);
                }
            }
        }
        None
    }

    /// The character is busy with an active state from now on, unless that state has just finished.
    fn stay(run: &Run, why: Option<ConditionId>, owner: usize, stage: usize) -> Option<Errand> {
        let ended = Tree::ends(run).any(|(depth, _)| depth == stage);
        (stage > 0 && !ended).then(|| Errand {
            why,
            owner: owner.min(stage - 1),
            entered: stage + 1,
            stage,
            been: why.map_or_else(|| vec![run.path[stage]], |_| Vec::new()),
        })
    }

    /// The states that finished, from the root down, without those whose end waits for an errand
    /// inside them.
    fn ends(run: &Run) -> impl Iterator<Item = (usize, Status)> {
        let finished = run.finished.iter().copied();
        finished.filter(|&(depth, _)| !run.errands.iter().any(|errand| errand.crosses(depth)))
    }

    /// Leaves a state that failed aside for a while, unless a transition says what to do. If it was
    /// in the sequence of a condition, the state where that sequence starts is left aside as well.
    fn set_aside(&self, run: &mut Run, input: &Input) {
        run.aside.retain(|&(_, until)| until > input.now);
        let now = Now {
            tick: input.now,
            facts: input.facts,
            aside: &[],
        };
        let failed: Vec<_> = Tree::ends(run)
            .filter(|&(depth, status)| {
                status == Status::Failed && self.follow(run, depth, status, now).is_none()
            })
            .collect();
        for (depth, _) in failed {
            let state = run.path[depth];
            let until = Tick(input.now.0.saturating_add(self.get(state).retry_after));
            let whys = run.errands.iter().filter(|errand| errand.stage == depth);
            let known = run.conditions.iter();
            let starts = known
                .filter(|known| whys.clone().any(|errand| errand.why == Some(known.id)))
                .map(|known| known.target);
            for state in starts.chain([state]) {
                run.aside.retain(|&(known, _)| known != state);
                run.aside.push((state, until));
            }
        }
    }

    /// The conditions that lead to an active state keep the character there.
    fn attach(&self, run: &mut Run, now: Now) {
        let busy = |known: &Known| {
            let mut errands = run.errands.iter();
            errands.any(|errand| errand.why == Some(known.id))
        };
        let stays = |known: &Known| {
            let owner = Tree::depth(run, known.id.state)?;
            let stage = Tree::depth(run, known.target)?;
            let asks = !known.spent && known.held == now.tick && !busy(known);
            (asks && self.is_worth_leading_to(known.target, now))
                .then(|| Tree::stay(run, Some(known.id), owner, stage))?
        };
        let staying: Vec<_> = run.conditions.iter().filter_map(stays).collect();
        run.errands.extend(staying);
    }

    /// The first condition that leads elsewhere: the one nearest to the root, then the first one
    /// written.
    ///
    /// One that has just started cuts the errands in its way, unless they come from a condition
    /// before it, or one before it waits for them. One that counted already waits for them.
    /// `old`: how many counted already. `busy`: the errands that go on. `limit`: the depth of the
    /// first state that ends in any case, with the conditions on it.
    fn lead(
        &self,
        run: &Run,
        old: usize,
        busy: &[&Errand],
        limit: usize,
        end: Option<&End>,
        now: Now,
    ) -> Option<Lead> {
        let order = |id: ConditionId| {
            let depth = Tree::depth(run, id.state);
            (depth.unwrap_or(usize::MAX), id.index)
        };
        let done = |id| {
            end.is_some_and(|end| {
                let mut over = end.over.iter();
                end.served && over.any(|&e| run.errands[e].why == Some(id))
            })
        };
        let asks = |(place, known): (usize, &Known)| {
            let owner = Tree::depth(run, known.id.state).filter(|&depth| depth < limit.max(1))?;
            let busy = busy.iter().any(|errand| errand.why == Some(known.id));
            // Nothing leaves the root, so nothing leads there.
            if known.target == Tree::ROOT {
                return None;
            }
            if known.spent || known.held != now.tick || busy || done(known.id) {
                return None;
            }
            let keep = match run.path.iter().position(|&s| s == known.target) {
                Some(depth) if Tree::ends(run).any(|(end, _)| end == depth) => depth,
                Some(_) => return None,
                None => common(&run.path, &self.way(known.target)),
            };
            let lead = Lead {
                why: Some(known.id),
                owner,
                target: known.target,
                keep,
            };
            Some((order(known.id), place >= old, lead))
        };
        let mut asking: Vec<_> = run
            .conditions
            .iter()
            .enumerate()
            .filter_map(asks)
            .filter(|(.., lead)| self.is_worth_leading_to(lead.target, now))
            .collect();
        asking.sort_by_key(|&(order, ..)| order);
        // How many states stay when one of those that wait leads.
        let mut waiting = 0;
        asking.into_iter().find_map(|(place, new, lead)| {
            // It does not lead through a state that finishes, unless that end then waits.
            let passes = run.finished.iter().all(|&(depth, _)| {
                let mut kept = busy.iter().filter(|errand| errand.stage < lead.keep);
                depth >= lead.keep
                    || lead.owner < depth
                    || depth == 0
                    || kept.any(|errand| errand.crosses(depth))
            });
            let mut in_the_way = busy
                .iter()
                .filter(|errand| errand.stage >= lead.keep)
                .peekable();
            let free = in_the_way.peek().is_none();
            let cuts = new
                && waiting < lead.keep
                && in_the_way.all(|errand| errand.why.is_none_or(|why| order(why) > place));
            if passes && (free || cuts) {
                return Some(lead);
            }
            waiting = waiting.max(lead.keep);
            None
        })
    }

    /// Whether a condition can lead there: no state on the way is closed or aside, and there is
    /// something worth trying inside.
    fn is_worth_leading_to(&self, target: StateId, now: Now) -> bool {
        let mut way = self.up(target);
        way.all(|s| self.open(s, now.facts) && !now.is_aside(s)) && self.worth(target, now)
    }

    /// The first state that finished, with what its end does to the errands.
    fn end(&self, run: &Run, now: Now) -> Option<End> {
        let (depth, status) = Tree::ends(run).next()?;
        let follow = self.follow(run, depth, status, now);
        let served = status == Status::Done || follow.is_some();
        let moves = |errand: &Errand| match &follow {
            Some((target, path)) => Tree::moves(run, errand, depth, *target, path),
            None => errand.stage == depth,
        };
        let moving: Vec<_> = run.errands.iter().filter(|errand| moves(errand)).collect();
        let leads_on = follow.as_ref().is_some_and(|(target, path)| {
            // Without a condition, a sequence that comes back to one of its states is over. Those
            // that meet are one.
            let itself = *target == run.path[depth];
            let plain = |errand: &Errand| {
                errand.why.is_none() || Tree::leaves(run, errand, depth, *target, path)
            };
            let back =
                |errand: &Errand| itself || errand.why.is_none() && errand.been.contains(target);
            if moving.is_empty() {
                !itself
            } else {
                !moving.iter().all(|errand| plain(errand))
                    || !moving.iter().any(|errand| back(errand))
            }
        });
        if leads_on {
            return Some(End {
                depth,
                served,
                follow,
                over: Vec::new(),
            });
        }
        // A group without a task never finishes, so an event that led there is over when what is
        // inside finishes: a state, or all that an errand entered.
        let mut errands: Vec<_> = run.errands.iter().enumerate().collect();
        errands.sort_by_key(|(_, errand)| std::cmp::Reverse(errand.stage));
        let mut ended = depth;
        let mut over = Vec::new();
        for (place, errand) in errands {
            let mut around = run.path[errand.stage..ended.max(errand.stage + 1)].iter();
            let ends_inside = errand.why.is_none()
                && errand.stage < depth
                && around.all(|&state| self.get(state).tasks.is_empty());
            if moves(errand) || ends_inside {
                if errand.entered <= errand.stage {
                    ended = ended.min(errand.entered);
                }
                over.push(place);
            }
        }
        Some(End {
            depth,
            served,
            follow: None,
            over,
        })
    }

    /// Whether the end of the state at `depth` takes an errand to `target`: it was there, or in a
    /// group that ends as well, or that starts over.
    fn moves(run: &Run, errand: &Errand, depth: usize, target: StateId, path: &[StateId]) -> bool {
        let keep = common(&run.path, path).min(depth);
        let back = run.path.iter().position(|&s| s == target);
        errand.stage == depth
            || errand.stage < depth
                && (errand.stage >= keep || back.is_some_and(|goal| errand.stage >= goal))
    }

    /// Whether the condition of an errand has had its turn once the end of the state at `depth`
    /// leads to `target`: the state that it is written on ends, starts over, or is the target.
    fn leaves(run: &Run, errand: &Errand, depth: usize, target: StateId, path: &[StateId]) -> bool {
        let keep = common(&run.path, path).min(depth);
        errand.why.is_some_and(|why| {
            let on = run.path[..keep].iter().position(|&s| s == why.state);
            on.is_none_or(|on| !path[on + 1..].contains(&target))
        })
    }

    /// The end of the state at `depth` leads to `target`. The errands that were there go on.
    fn follow_to(
        run: &mut Run,
        depth: usize,
        target: StateId,
        path: Vec<StateId>,
        freed: &[usize],
    ) -> Change {
        let keep = common(&run.path, &path).min(depth);
        let goal = path.iter().position(|&s| s == target).unwrap_or(0);
        let (mut moving, others): (Vec<_>, Vec<_>) = std::mem::take(&mut run.errands)
            .into_iter()
            .partition(|errand| Tree::moves(run, errand, depth, target, &path));
        for errand in &mut moving {
            if Tree::leaves(run, errand, depth, target, &path) {
                Tree::spend(run, errand.why.take());
                errand.been = vec![run.path[depth]];
            }
        }
        let (mut errands, mut gone): (Vec<_>, Vec<_>) =
            others.into_iter().partition(|errand| errand.stage < keep);
        if goal == 0 {
            // Back to the root, where the AI chooses: nothing is left to do.
            for errand in moving {
                Tree::spend(run, errand.why);
            }
            return Change {
                path,
                keep,
                errands,
            };
        }
        if moving.is_empty() {
            moving.push(Errand {
                why: None,
                owner: goal - 1,
                entered: goal + 1,
                stage: goal,
                been: vec![run.path[depth]],
            });
        }
        let (plain, mut going): (Vec<_>, Vec<_>) =
            moving.into_iter().partition(|errand| errand.why.is_none());
        if plain.iter().any(|errand| errand.been.contains(&target)) {
            gone.extend(plain);
        } else {
            // Those that meet are one from there on.
            going.extend(plain.into_iter().reduce(|mut one, other| {
                one.owner = one.owner.min(other.owner);
                one.entered = one.entered.min(other.entered);
                one.been.extend(other.been);
                one
            }));
        }
        let owed = freed
            .iter()
            .copied()
            .chain(gone.iter().flat_map(Errand::led));
        let entered = owed
            .min()
            .unwrap_or(goal + 1)
            .min(keep.max(1))
            .min(goal + 1);
        for mut errand in going {
            if errand.why.is_none() {
                errand.been.push(target);
            }
            errand.owner = errand.owner.min(keep.min(goal).saturating_sub(1));
            errand.entered = errand.entered.min(entered);
            errand.stage = goal;
            errands.push(errand);
        }
        Change {
            path,
            keep,
            errands,
        }
    }

    /// An event or a condition leads elsewhere.
    fn lead_to(
        &self,
        run: &mut Run,
        lead: &Lead,
        end: Option<&End>,
        freed: &[usize],
        now: Now,
    ) -> Change {
        let Lead {
            why,
            owner,
            target,
            keep,
        } = *lead;
        let way = self.way(target);
        let stage = way.len() - 1;
        // A condition that leads again starts anew.
        let (mut errands, gone) = Tree::keep_errands(run, end, |errand, _| {
            errand.stage < keep && (why.is_none() || errand.why != why)
        });
        if stage > 0 {
            let owed = freed
                .iter()
                .copied()
                .chain(gone.iter().flat_map(Errand::led));
            errands.push(Errand {
                why,
                owner: owner.min(keep.saturating_sub(1)),
                entered: owed.min().unwrap_or(keep).min(keep).max(1),
                stage,
                been: why.map_or_else(|| vec![target], |_| Vec::new()),
            });
        }
        Change {
            path: self.descend(way, now),
            keep,
            errands,
        }
    }

    /// The errands that go on, and the others. The condition of one that is done has had its turn, even if
    /// something else comes at that very step. The condition of one that failed, or that something
    /// cut, leads again later. `goes_on` also learns whether an errand is over.
    fn keep_errands(
        run: &mut Run,
        end: Option<&End>,
        goes_on: impl Fn(&Errand, bool) -> bool,
    ) -> (Vec<Errand>, Vec<Errand>) {
        let (mut errands, mut gone) = (Vec::new(), Vec::new());
        for (place, errand) in std::mem::take(&mut run.errands).into_iter().enumerate() {
            let over = end.filter(|end| end.over.contains(&place));
            if over.is_some_and(|end| end.served) {
                Tree::spend(run, errand.why);
            }
            if goes_on(&errand, over.is_some()) {
                errands.push(errand);
            } else {
                gone.push(errand);
            }
        }
        (errands, gone)
    }

    fn spend(run: &mut Run, why: Option<ConditionId>) {
        for known in &mut run.conditions {
            known.spent |= Some(known.id) == why;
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
    /// protects it from scores. `freed`: what led there is over, so the group chooses again.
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

    fn enter(&self, state: StateId, tasks: &mut dyn Tasks) {
        for task in &self.get(state).tasks {
            tasks.enter(task.id);
        }
    }

    fn apply(&self, run: &mut Run, change: Change, now: Tick, tasks: &mut dyn Tasks) {
        let Change {
            path,
            keep,
            errands,
        } = change;
        run.errands = errands;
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
