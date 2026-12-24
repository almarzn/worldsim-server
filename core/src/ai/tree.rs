#![expect(dead_code, reason = "step reads these, and arrives in the next commit")]

use super::names::ids;
use super::score::Utility;
use super::{Consideration, FactId, FactTable, Facts, Score, Table};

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

#[derive(Clone, Debug)]
pub(crate) struct State {
    pub(crate) name: String,
    pub(crate) parent: Option<StateId>,
    pub(crate) conditions: Vec<Condition>,
    pub(crate) utility: Utility,
    pub(crate) tasks: Vec<TaskId>,
    pub(crate) transitions: Vec<Transition>,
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
    /// do not hold scores 0. Empty when `group` is not a group of this tree.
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

    pub(crate) fn score(&self, state: StateId, facts: &dyn Facts) -> Score {
        let state = self.get(state);
        if all_hold(&state.conditions, facts) {
            state.utility.score(facts)
        } else {
            Score::ZERO
        }
    }
}

/// The description of one state and everything under it.
#[derive(Clone, Debug)]
pub struct StateDef {
    name: String,
    conditions: Vec<Condition<String>>,
    utility: Utility<String>,
    tasks: Vec<String>,
    transitions: Vec<(Trigger<String, String>, String)>,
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

    pub fn on_done(self, to: impl Into<String>) -> Self {
        self.on(Trigger::Done, to)
    }

    pub fn on_failed(self, to: impl Into<String>) -> Self {
        self.on(Trigger::Failed, to)
    }

    pub fn on_event(self, event: impl Into<String>, to: impl Into<String>) -> Self {
        self.on(Trigger::Event(event.into()), to)
    }

    /// Fires while all the conditions hold, unless `to` is already active.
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
    /// A limit that is not finite, or a range from a value to itself.
    BadNumber {
        state: String,
        fact: String,
    },
}

/// Turns a description, which refers to everything by name, into a [`Tree`].
#[derive(Clone, Debug)]
pub struct TreeBuilder<'a> {
    names: &'a Vocabulary,
    root: StateDef,
}

impl<'a> TreeBuilder<'a> {
    pub fn new(names: &'a Vocabulary, root: StateDef) -> Self {
        Self { names, root }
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
        Ok(Tree { states })
    }

    fn resolve(&self, entry: &Found, all: &[Found]) -> Result<State, TreeError> {
        let def = entry.def;
        let state = || def.name.clone();
        let fact = |name: &String| {
            self.names
                .facts
                .get(name)
                .ok_or_else(|| TreeError::UnknownFact {
                    state: state(),
                    fact: name.clone(),
                })
        };
        let bad_number = |name: &String| TreeError::BadNumber {
            state: state(),
            fact: name.clone(),
        };
        let condition = |c: &Condition<String>| {
            let (Condition::AtLeast(name, limit) | Condition::AtMost(name, limit)) = c;
            if !limit.is_finite() {
                return Err(bad_number(name));
            }
            Ok(match c {
                Condition::AtLeast(..) => Condition::AtLeast(fact(name)?, *limit),
                Condition::AtMost(..) => Condition::AtMost(fact(name)?, *limit),
            })
        };

        let considerations = def
            .utility
            .considerations
            .iter()
            .map(|c| {
                if !c.from.is_finite() || !c.to.is_finite() || c.from == c.to {
                    return Err(bad_number(&c.fact));
                }
                Ok(Consideration::new(fact(&c.fact)?, c.from, c.to, c.curve))
            })
            .collect::<Result<_, _>>()?;

        let tasks = def
            .tasks
            .iter()
            .map(|name| {
                self.names
                    .tasks
                    .get(name)
                    .ok_or_else(|| TreeError::UnknownTask {
                        state: state(),
                        task: name.clone(),
                    })
            })
            .collect::<Result<_, _>>()?;

        let transitions =
            def.transitions
                .iter()
                .map(|(trigger, target)| {
                    let on = match trigger {
                        Trigger::Done => Trigger::Done,
                        Trigger::Failed => Trigger::Failed,
                        Trigger::Event(name) => {
                            let event = self.names.events.get(name).ok_or_else(|| {
                                TreeError::UnknownEvent {
                                    state: state(),
                                    event: name.clone(),
                                }
                            })?;
                            Trigger::Event(event)
                        }
                        Trigger::When(all) => {
                            Trigger::When(all.iter().map(condition).collect::<Result<_, _>>()?)
                        }
                    };
                    let to = all
                        .iter()
                        .position(|f| f.def.name == *target)
                        .and_then(|index| u16::try_from(index).ok())
                        .map(StateId)
                        .ok_or_else(|| TreeError::UnknownState {
                            state: state(),
                            target: target.clone(),
                        })?;
                    Ok(Transition { on, to })
                })
                .collect::<Result<_, _>>()?;

        let kind = match &def.group {
            None => Kind::Leaf,
            Some((pick, _)) => Kind::Group {
                pick: *pick,
                children: entry.children.clone(),
            },
        };

        Ok(State {
            name: state(),
            parent: entry.parent,
            conditions: def
                .conditions
                .iter()
                .map(condition)
                .collect::<Result<_, _>>()?,
            utility: Utility::new(def.utility.weight, considerations),
            tasks,
            transitions,
            kind,
        })
    }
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
