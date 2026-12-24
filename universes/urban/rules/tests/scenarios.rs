#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

use worldsim_core::Tick;
use worldsim_core::ai::{Ai, Input, Run, Status, TaskId, Tasks, Vocabulary};
use worldsim_urban_rules::{Person, Urban};

struct Log<'a> {
    names: &'a Vocabulary,
    lines: Vec<String>,
}

impl Tasks for Log<'_> {
    fn enter(&mut self, task: TaskId) {
        let name = self.names.tasks.name(task).unwrap();
        self.lines.push(format!("+{name}"));
    }

    fn tick(&mut self, _: TaskId) -> Status {
        Status::Running
    }

    fn exit(&mut self, task: TaskId) {
        let name = self.names.tasks.name(task).unwrap();
        self.lines.push(format!("-{name}"));
    }
}

fn step(world: &Urban, run: &mut Run, person: &Person) -> String {
    let facts = world.facts(person);
    let input = Input {
        now: Tick(0),
        facts: &facts,
        events: &[],
    };
    let mut log = Log {
        names: world.names(),
        lines: Vec::new(),
    };
    world.tree().step(run, &input, &mut log);
    log.lines.join(" ")
}

const THREATENED: Person = Person {
    threat: 1.0,
    threat_distance: 20.0,
    courage: 0.9,
    health: 1.0,
};

#[test]
fn the_person_matters() {
    let world = Urban::new().unwrap();
    let fearful = Person {
        courage: 0.1,
        ..THREATENED
    };
    assert_eq!(step(&world, &mut Run::default(), &THREATENED), "+fight");
    assert_eq!(step(&world, &mut Run::default(), &fearful), "+flee");
}

#[test]
fn the_situation_matters() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let mut person = THREATENED;
    assert_eq!(step(&world, &mut run, &person), "+fight");
    person.health = 0.05;
    assert_eq!(step(&world, &mut run, &person), "-fight +flee");
}

#[test]
fn a_threat_interrupts_calm_and_calm_returns_after_it() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let calm = Person {
        threat: 0.0,
        ..THREATENED
    };
    assert_eq!(step(&world, &mut run, &calm), "+stroll");
    assert_eq!(step(&world, &mut run, &THREATENED), "-stroll +fight");
    assert_eq!(step(&world, &mut run, &calm), "-fight +stroll");
    let hurt = Person {
        health: 0.2,
        ..calm
    };
    assert_eq!(step(&world, &mut run, &hurt), "-stroll +rest");
}
