use super::names::ids;
use super::score::Utility;
use crate::TICKS_PER_SECOND;

use super::{Consideration, FactId, FactTable, Facts, NameError, Score, Status, Table, traps};

ids!(
    /// A state of one [`Tree`]. Opaque.
    ///
    /// ```
    /// use worldsim_core::ai::{StateDef, TreeBuilder, Vocabulary};
    /// let tree = TreeBuilder::new(&Vocabulary::default(), StateDef::leaf("idle")).build().unwrap();
    /// let idle = tree.state("idle").unwrap();
    /// assert!(idle == idle);
    /// ```
    ///
    /// ```compile_fail,E0308
    /// use worldsim_core::ai::{StateDef, TreeBuilder, Vocabulary};
    /// let tree = TreeBuilder::new(&Vocabulary::default(), StateDef::leaf("idle")).build().unwrap();
    /// let idle = tree.state("idle").unwrap();
    /// assert!(idle == 0);
    /// ```
    StateId,
    /// A task a universe declared. Opaque.
    TaskId,
    /// An event a universe declared. Opaque.
    EventId
);

pub type TaskTable = Table<TaskId>;
pub type EventTable = Table<EventId>;

/// The names a universe declares at start-up.
///
/// ```
/// let mut names = worldsim_core::ai::Vocabulary::default();
/// let fact = names.facts.declare("a").unwrap();
/// let task = names.tasks.declare("b").unwrap();
/// let event = names.events.declare("c").unwrap();
/// assert!(fact == fact && task == task && event == event);
/// ```
///
/// An ID cannot be compared to a literal.
///
/// ```compile_fail,E0308
/// let mut names = worldsim_core::ai::Vocabulary::default();
/// let fact = names.facts.declare("a").unwrap();
/// assert!(fact == 0);
/// ```
///
/// ```compile_fail,E0308
/// let mut names = worldsim_core::ai::Vocabulary::default();
/// let task = names.tasks.declare("b").unwrap();
/// assert!(task == 0);
/// ```
///
/// ```compile_fail,E0308
/// let mut names = worldsim_core::ai::Vocabulary::default();
/// let event = names.events.declare("c").unwrap();
/// assert!(event == 0);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Vocabulary {
    pub facts: FactTable,
    pub tasks: TaskTable,
    pub events: EventTable,
}

/// A test on one fact. `F` is a [`FactId`], or a fact's name while a tree is being described.
#[derive(Clone, Debug, PartialEq)]
pub enum Condition<F = FactId> {
    AtLeast(F, f32),
    AtMost(F, f32),
}

impl Condition {
    pub(crate) fn holds(&self, facts: &dyn Facts) -> bool {
        match *self {
            Condition::AtLeast(fact, limit) => facts.number(fact) >= limit,
            Condition::AtMost(fact, limit) => facts.number(fact) <= limit,
        }
    }
}

pub(crate) fn all_hold(conditions: &[Condition], facts: &dyn Facts) -> bool {
    conditions.iter().all(|c| c.holds(facts))
}

/// How a group chooses among its children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// The first child whose conditions hold.
    First,
    /// The best score. The active child gets the bonus, so it does not flicker.
    Best { keep_bonus: Score },
}

#[derive(Clone, Debug)]
pub(crate) enum Trigger<F = FactId, E = EventId> {
    Done,
    Failed,
    Event(E),
    When(Vec<Condition<F>>),
}

impl Trigger {
    /// Whether the end of a state triggers it.
    pub(crate) fn follows(&self, end: Status) -> bool {
        matches!(
            (self, end),
            (Trigger::Done, Status::Done) | (Trigger::Failed, Status::Failed)
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Transition {
    pub(crate) on: Trigger,
    pub(crate) to: StateId,
}

#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Group { pick: Pick, children: Vec<StateId> },
    Leaf,
}

/// A task with its name, which a save keeps because IDs change from one version to the next.
#[derive(Clone, Debug)]
pub(crate) struct Task {
    pub(crate) id: TaskId,
    pub(crate) name: String,
}

#[derive(Clone, Debug)]
pub(crate) struct State {
    pub(crate) name: String,
    pub(crate) parent: Option<StateId>,
    pub(crate) conditions: Vec<Condition>,
    pub(crate) utility: Utility,
    pub(crate) tasks: Vec<Task>,
    pub(crate) transitions: Vec<Transition>,
    pub(crate) retry_after: u64,
    pub(crate) kind: Kind,
}

/// Immutable once built, shared by every character that uses it.
#[derive(Clone, Debug)]
pub struct Tree {
    states: Vec<State>,
}

impl Tree {
    /// The most states on a path from the root to a leaf.
    pub const MAX_DEPTH: usize = 8;

    pub(crate) const ROOT: StateId = StateId(0);

    pub fn state(&self, name: &str) -> Option<StateId> {
        let index = self.states.iter().position(|s| s.name == name)?;
        u16::try_from(index).ok().map(StateId)
    }

    pub fn name(&self, state: StateId) -> Option<&str> {
        self.states
            .get(usize::from(state.0))
            .map(|s| s.name.as_str())
    }

    /// Each child of `group` with its score, without any keep bonus. A child whose conditions
    /// do not hold scores 0, and so does a group with nothing open inside. Empty when `group` is not a group of this tree.
    pub fn scores(&self, group: StateId, facts: &dyn Facts) -> Vec<(StateId, Score)> {
        let Some(State {
            kind: Kind::Group { children, .. },
            ..
        }) = self.states.get(usize::from(group.0))
        else {
            return Vec::new();
        };
        children
            .iter()
            .map(|&child| (child, self.score(child, facts)))
            .collect()
    }

    pub(crate) fn get(&self, state: StateId) -> &State {
        &self.states[usize::from(state.0)]
    }

    pub(crate) fn has(&self, state: StateId) -> bool {
        usize::from(state.0) < self.states.len()
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = (StateId, &State)> {
        (0..).map(StateId).zip(&self.states)
    }

    /// The states from `state` up to the root.
    pub(crate) fn up(&self, state: StateId) -> impl Iterator<Item = StateId> {
        std::iter::successors(Some(state), |&state| self.get(state).parent)
    }

    /// The states from the root down to `state`.
    pub(crate) fn way(&self, state: StateId) -> Vec<StateId> {
        let mut way: Vec<_> = self.up(state).collect();
        way.reverse();
        way
    }

    pub(crate) fn score(&self, state: StateId, facts: &dyn Facts) -> Score {
        if self.can_enter(state, facts) {
            self.get(state).utility.score(facts)
        } else {
            Score::ZERO
        }
    }
}

/// The description of one state and everything under it.
#[must_use]
#[derive(Clone, Debug)]
pub struct StateDef {
    name: String,
    conditions: Vec<Condition<String>>,
    utility: Utility<String>,
    tasks: Vec<String>,
    transitions: Vec<(Trigger<String, String>, String)>,
    retry_after: u64,
    group: Option<(Pick, Vec<StateDef>)>,
}

impl StateDef {
    pub fn leaf(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            conditions: Vec::new(),
            utility: Utility::default(),
            tasks: Vec::new(),
            transitions: Vec::new(),
            retry_after: TICKS_PER_SECOND,
            group: None,
        }
    }

    pub fn group(
        name: impl Into<String>,
        pick: Pick,
        children: impl IntoIterator<Item = StateDef>,
    ) -> Self {
        Self {
            group: Some((pick, children.into_iter().collect())),
            ..Self::leaf(name)
        }
    }

    /// Adds a condition. All of them must hold for the state to be chosen and to stay active.
    pub fn when<S: Into<String>>(mut self, condition: Condition<S>) -> Self {
        self.conditions.push(by_name(condition));
        self
    }

    pub fn utility<S: Into<String>>(mut self, utility: Utility<S>) -> Self {
        let considerations = utility
            .considerations
            .into_iter()
            .map(|c| Consideration::new(c.fact.into(), c.from, c.to, c.curve))
            .collect();
        self.utility = Utility::new(utility.weight, considerations);
        self
    }

    /// Adds a task that runs while the state is active.
    pub fn task(mut self, name: impl Into<String>) -> Self {
        self.tasks.push(name.into());
        self
    }

    /// When the state fails and no [`on_failed`](Self::on_failed) says what to do, it is
    /// left aside for this many ticks, unless nothing else is open. One second by default.
    pub fn retry_after(mut self, ticks: u64) -> Self {
        self.retry_after = ticks;
        self
    }

    pub fn on_done(self, to: impl Into<String>) -> Self {
        self.on(Trigger::Done, to)
    }

    pub fn on_failed(self, to: impl Into<String>) -> Self {
        self.on(Trigger::Failed, to)
    }

    /// The deepest active state that handles an event decides. If `to` is already active, nothing
    /// starts over, but the character is busy there until `to`, and where its end leads, are over.
    pub fn on_event(self, event: impl Into<String>, to: impl Into<String>) -> Self {
        self.on(Trigger::Event(event.into()), to)
    }

    /// Leads to `to` when all the conditions hold, then to where its end leads, and so on. The
    /// character is busy until that sequence is over: scores beside the states that it goes through
    /// wait.
    ///
    /// Conditions that start to hold lead at once, unless the character is busy because of others
    /// nearer to the root, or written before. Those that held already wait until it is free.
    ///
    /// They lead there once. When the whole sequence is done, or leaves the state that they are
    /// written on, they have to stop before they count again. If something cuts the sequence, they
    /// lead to `to` again after it. If a state of the sequence fails, they do so after its
    /// [`retry_after`](Self::retry_after).
    ///
    /// They stop once they have not held for [`Tree::LINGER`] ticks. The sequence is over then, and
    /// the AI chooses again. To stay in `to` for as long as they hold, use a task that does not
    /// finish, or a group without a task.
    ///
    /// `to` must be inside this state, since the conditions only count while this state is active.
    /// To lead from one state to another, write them on the group around both.
    pub fn on_when<S: Into<String>>(
        self,
        conditions: impl IntoIterator<Item = Condition<S>>,
        to: impl Into<String>,
    ) -> Self {
        let conditions = conditions.into_iter().map(by_name).collect();
        self.on(Trigger::When(conditions), to)
    }

    fn on(mut self, trigger: Trigger<String, String>, to: impl Into<String>) -> Self {
        self.transitions.push((trigger, to.into()));
        self
    }
}

fn by_name<S: Into<String>>(condition: Condition<S>) -> Condition<String> {
    match condition {
        Condition::AtLeast(fact, limit) => Condition::AtLeast(fact.into(), limit),
        Condition::AtMost(fact, limit) => Condition::AtMost(fact.into(), limit),
    }
}

/// Why a tree was refused. `state` and `name` are the names at fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// A name of the vocabulary was refused.
    Name(NameError),
    UnknownFact {
        state: String,
        fact: String,
    },
    UnknownTask {
        state: String,
        task: String,
    },
    UnknownEvent {
        state: String,
        event: String,
    },
    UnknownState {
        state: String,
        target: String,
    },
    DuplicateState {
        name: String,
    },
    EmptyGroup {
        name: String,
    },
    /// A state and one around it, or the same state twice, have this task. It would start twice.
    RepeatedTask {
        state: String,
        task: String,
    },
    TooDeep {
        name: String,
    },
    TooManyStates {
        name: String,
    },
    /// The root has no parent to leave it for, so it cannot have conditions.
    ConditionOnRoot {
        name: String,
    },
    /// Conditions are read while `state` is active, so they can only lead inside it. Write them on
    /// a group around `state` and `target`.
    ConditionLeadsOutside {
        state: String,
        target: String,
    },
    /// A condition leads to `ring`, where the end of each state leads to the next one. As long as
    /// the condition holds, `forgotten`, beside them, waits, however good its score. Let one of
    /// them end without a transition, or write the condition on a group that only holds the ring.
    RingBesideOthers {
        ring: Vec<String>,
        forgotten: String,
    },
    /// A limit that is not finite, or a range too narrow or too wide to divide by.
    BadNumber {
        state: String,
        fact: String,
    },
}

impl From<NameError> for TreeError {
    fn from(error: NameError) -> Self {
        Self::Name(error)
    }
}

/// Turns a description, which refers to everything by name, into a [`Tree`].
#[derive(Clone, Debug)]
pub struct TreeBuilder<'a> {
    names: &'a Vocabulary,
    root: StateDef,
    rings: bool,
}

impl<'a> TreeBuilder<'a> {
    pub fn new(names: &'a Vocabulary, root: StateDef) -> Self {
        Self {
            names,
            root,
            rings: false,
        }
    }

    /// Accepts a condition that leads to a ring beside other states, for a tree where only events,
    /// other conditions or the end of that condition should stop the ring.
    #[must_use]
    pub fn allow_rings(self) -> Self {
        Self {
            rings: true,
            ..self
        }
    }

    pub fn build(self) -> Result<Tree, TreeError> {
        if !self.root.conditions.is_empty() {
            return Err(TreeError::ConditionOnRoot {
                name: self.root.name,
            });
        }
        let mut found = Vec::new();
        collect(&self.root, None, 1, &mut found)?;

        let states = found
            .iter()
            .map(|entry| self.resolve(entry, &found))
            .collect::<Result<_, _>>()?;
        let tree = Tree { states };
        traps::conditions_lead_inside(&tree)?;
        if !self.rings {
            traps::no_ring_beside_others(&tree)?;
        }
        Ok(tree)
    }

    fn resolve(&self, entry: &Found, all: &[Found]) -> Result<State, TreeError> {
        let def = entry.def;
        let considerations = def
            .utility
            .considerations
            .iter()
            .map(|c| {
                if !(c.to - c.from).is_normal() {
                    return Err(bad_number(def, &c.fact));
                }
                let fact = self.fact(def, &c.fact)?;
                Ok(Consideration::new(fact, c.from, c.to, c.curve))
            })
            .collect::<Result<_, _>>()?;
        let tasks = def
            .tasks
            .iter()
            .map(|name| {
                let unknown = || TreeError::UnknownTask {
                    state: def.name.clone(),
                    task: name.clone(),
                };
                let named = |id| Task {
                    id,
                    name: name.clone(),
                };
                self.names.tasks.get(name).map(named).ok_or_else(unknown)
            })
            .collect::<Result<_, _>>()?;
        let transitions = def
            .transitions
            .iter()
            .map(|(trigger, target)| {
                Ok(Transition {
                    on: self.trigger(def, trigger)?,
                    to: find(def, target, all)?,
                })
            })
            .collect::<Result<_, TreeError>>()?;
        let kind = match &def.group {
            None => Kind::Leaf,
            Some((pick, _)) => Kind::Group {
                pick: *pick,
                children: entry.children.clone(),
            },
        };

        Ok(State {
            name: def.name.clone(),
            parent: entry.parent,
            conditions: self.conditions(def, &def.conditions)?,
            utility: Utility::new(def.utility.weight, considerations),
            tasks,
            transitions,
            retry_after: def.retry_after,
            kind,
        })
    }

    fn fact(&self, def: &StateDef, name: &str) -> Result<FactId, TreeError> {
        let unknown = || TreeError::UnknownFact {
            state: def.name.clone(),
            fact: name.to_owned(),
        };
        self.names.facts.get(name).ok_or_else(unknown)
    }

    fn conditions(
        &self,
        def: &StateDef,
        conditions: &[Condition<String>],
    ) -> Result<Vec<Condition>, TreeError> {
        conditions
            .iter()
            .map(|c| {
                let (Condition::AtLeast(name, limit) | Condition::AtMost(name, limit)) = c;
                if !limit.is_finite() {
                    return Err(bad_number(def, name));
                }
                let fact = self.fact(def, name)?;
                Ok(match c {
                    Condition::AtLeast(..) => Condition::AtLeast(fact, *limit),
                    Condition::AtMost(..) => Condition::AtMost(fact, *limit),
                })
            })
            .collect()
    }

    fn trigger(
        &self,
        def: &StateDef,
        trigger: &Trigger<String, String>,
    ) -> Result<Trigger, TreeError> {
        Ok(match trigger {
            Trigger::Done => Trigger::Done,
            Trigger::Failed => Trigger::Failed,
            Trigger::Event(name) => {
                let unknown = || TreeError::UnknownEvent {
                    state: def.name.clone(),
                    event: name.clone(),
                };
                Trigger::Event(self.names.events.get(name).ok_or_else(unknown)?)
            }
            Trigger::When(all) => Trigger::When(self.conditions(def, all)?),
        })
    }
}

fn bad_number(def: &StateDef, fact: &str) -> TreeError {
    TreeError::BadNumber {
        state: def.name.clone(),
        fact: fact.to_owned(),
    }
}

fn find(def: &StateDef, target: &str, all: &[Found]) -> Result<StateId, TreeError> {
    all.iter()
        .position(|f| f.def.name == target)
        .and_then(|index| u16::try_from(index).ok())
        .map(StateId)
        .ok_or_else(|| TreeError::UnknownState {
            state: def.name.clone(),
            target: target.to_owned(),
        })
}

struct Found<'a> {
    def: &'a StateDef,
    parent: Option<StateId>,
    children: Vec<StateId>,
}

fn collect<'a>(
    def: &'a StateDef,
    parent: Option<StateId>,
    depth: usize,
    found: &mut Vec<Found<'a>>,
) -> Result<StateId, TreeError> {
    let name = || def.name.clone();
    if depth > Tree::MAX_DEPTH {
        return Err(TreeError::TooDeep { name: name() });
    }
    if found.iter().any(|f| f.def.name == def.name) {
        return Err(TreeError::DuplicateState { name: name() });
    }
    let mut tasks_around = Vec::new();
    let mut around = parent;
    while let Some(state) = around {
        let state = &found[usize::from(state.0)];
        tasks_around.extend(&state.def.tasks);
        around = state.parent;
    }
    for task in &def.tasks {
        if tasks_around.contains(&task) {
            return Err(TreeError::RepeatedTask {
                state: name(),
                task: task.clone(),
            });
        }
        tasks_around.push(task);
    }
    let Ok(index) = u16::try_from(found.len()) else {
        return Err(TreeError::TooManyStates { name: name() });
    };
    let id = StateId(index);
    found.push(Found {
        def,
        parent,
        children: Vec::new(),
    });
    if let Some((_, children)) = &def.group {
        if children.is_empty() {
            return Err(TreeError::EmptyGroup { name: name() });
        }
        for child in children {
            let child = collect(child, Some(id), depth + 1, found)?;
            found[usize::from(index)].children.push(child);
        }
    }
    Ok(id)
}
