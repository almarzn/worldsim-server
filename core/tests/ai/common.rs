use std::collections::BTreeMap;

use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Condition, Consideration, Curve, FactId, Facts, Input, Run, Score, Status, TaskId, Tasks,
    Utility, Vocabulary,
};

/// Facts `x`, `y`, `z`, events `go`, `jump`, and the tasks a test asks for.
pub fn names(tasks: &[&str]) -> Vocabulary {
    let mut names = Vocabulary::default();
    for fact in ["x", "y", "z"] {
        names.facts.declare(fact).unwrap();
    }
    for event in ["go", "jump"] {
        names.events.declare(event).unwrap();
    }
    for task in tasks {
        names.tasks.declare(*task).unwrap();
    }
    names
}

pub fn scored_by(fact: &str) -> Utility<&str> {
    Utility::new(
        Score::ONE,
        vec![Consideration::new(fact, 0.0, 1.0, Curve::Linear)],
    )
}

pub fn high(fact: &str) -> Condition<&str> {
    Condition::AtLeast(fact, 0.5)
}

#[derive(Default)]
pub struct Values(Vec<(FactId, f32)>);

impl Facts for Values {
    fn number(&self, fact: FactId) -> f32 {
        self.0.iter().find(|(f, _)| *f == fact).map_or(0.0, |v| v.1)
    }
}

/// Records what a character does: `+task` when entered, `-task` when left, `~task` when resumed,
/// `!task` when dropped because the character starts from the top.
#[derive(Default)]
struct Log {
    names: Vocabulary,
    active: Vec<TaskId>,
    lines: Vec<String>,
    results: BTreeMap<TaskId, Status>,
}

impl Log {
    fn line(&mut self, sign: char, task: TaskId) {
        let name = self.names.tasks.name(task).unwrap();
        self.lines.push(format!("{sign}{name}"));
    }
}

impl Tasks for Log {
    fn forget_all(&mut self) {
        for task in std::mem::take(&mut self.active) {
            self.line('!', task);
        }
    }

    fn enter(&mut self, task: TaskId) {
        self.active.push(task);
        self.line('+', task);
    }

    fn resume(&mut self, task: TaskId) {
        self.active.push(task);
        self.line('~', task);
    }

    fn tick(&mut self, task: TaskId) -> Status {
        *self.results.get(&task).unwrap_or(&Status::Running)
    }

    fn exit(&mut self, task: TaskId) {
        self.active.retain(|&active| active != task);
        self.line('-', task);
    }
}

/// One character on one AI.
pub struct Character {
    pub run: Run,
    facts: Values,
    log: Log,
    now: u64,
}

impl Character {
    pub fn new(names: &Vocabulary) -> Self {
        Self {
            run: Run::default(),
            facts: Values::default(),
            log: Log {
                names: names.clone(),
                ..Log::default()
            },
            now: 0,
        }
    }

    pub fn set(&mut self, fact: &str, value: f32) {
        let fact = self.log.names.facts.get(fact).unwrap();
        self.facts.0.retain(|(f, _)| *f != fact);
        self.facts.0.push((fact, value));
    }

    /// What `task` answers from now on.
    pub fn result(&mut self, task: &str, status: Status) {
        let task = self.log.names.tasks.get(task).unwrap();
        self.log.results.insert(task, status);
    }

    /// Runs one tick and returns what was entered and left during it.
    pub fn step(&mut self, ai: &dyn Ai) -> String {
        self.step_with(ai, &[])
    }

    pub fn step_with(&mut self, ai: &dyn Ai, events: &[&str]) -> String {
        let events: Vec<_> = events
            .iter()
            .map(|e| self.log.names.events.get(e).unwrap())
            .collect();
        let input = Input {
            now: Tick(self.now),
            facts: &self.facts,
            events: &events,
        };
        self.now += 1;
        ai.step(&mut self.run, &input, &mut self.log);
        std::mem::take(&mut self.log.lines).join(" ")
    }
}

/// The states inside `state`, itself included. A condition can only lead there.
pub fn inside(children: &[Vec<usize>], state: usize) -> Vec<usize> {
    let mut inside = vec![state];
    let mut next = 0;
    while let Some(&state) = inside.get(next) {
        inside.extend(&children[state]);
        next += 1;
    }
    inside
}

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn unit(&mut self) -> f32 {
        f32::from(u16::try_from(self.next() % 1001).unwrap()) / 1000.0
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        let count = u64::try_from(from.len()).unwrap();
        from[usize::try_from(self.next() % count).unwrap()]
    }
}
