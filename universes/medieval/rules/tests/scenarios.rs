#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

use worldsim_core::Tick;
use worldsim_core::ai::{Ai, Input, Run, Status, TaskId, Tasks, Vocabulary};
use worldsim_medieval_rules::{Medieval, Villager};

struct Log<'a> {
    names: &'a Vocabulary,
    lines: Vec<String>,
}

impl Tasks for Log<'_> {
    fn forget_all(&mut self) {}

    fn enter(&mut self, task: TaskId) {
        let name = self.names.tasks.name(task).unwrap();
        self.lines.push(format!("+{name}"));
    }

    fn resume(&mut self, _: TaskId) {}

    fn tick(&mut self, _: TaskId) -> Status {
        Status::Running
    }

    fn exit(&mut self, task: TaskId) {
        let name = self.names.tasks.name(task).unwrap();
        self.lines.push(format!("-{name}"));
    }
}

fn step(world: &Medieval, run: &mut Run, villager: &Villager) -> String {
    let facts = world.facts(villager);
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

const THREATENED: Villager = Villager {
    threat: 1.0,
    threat_distance: 40.0,
    courage: 0.9,
    health: 1.0,
    has_horse: true,
    arrows: 12,
};

#[test]
fn the_person_matters() {
    let world = Medieval::new().unwrap();
    let fearful = Villager {
        courage: 0.1,
        ..THREATENED
    };
    assert_eq!(
        step(&world, &mut Run::default(), &THREATENED),
        "+loose_arrows"
    );
    assert_eq!(step(&world, &mut Run::default(), &fearful), "+gallop_away");
}

#[test]
fn the_situation_matters() {
    let world = Medieval::new().unwrap();
    let mut run = Run::default();
    let mut villager = THREATENED;
    assert_eq!(step(&world, &mut run, &villager), "+loose_arrows");
    villager.health = 0.05;
    assert_eq!(
        step(&world, &mut run, &villager),
        "-loose_arrows +gallop_away"
    );
}

#[test]
fn without_arrows_nobody_shoots() {
    let world = Medieval::new().unwrap();
    let empty = Villager {
        arrows: 0,
        ..THREATENED
    };
    assert_eq!(step(&world, &mut Run::default(), &empty), "+gallop_away");
}

#[test]
fn a_threat_interrupts_calm_and_calm_returns_after_it() {
    let world = Medieval::new().unwrap();
    let mut run = Run::default();
    let calm = Villager {
        threat: 0.0,
        ..THREATENED
    };
    assert_eq!(step(&world, &mut run, &calm), "+walk");
    assert_eq!(step(&world, &mut run, &THREATENED), "-walk +loose_arrows");
    assert_eq!(step(&world, &mut run, &calm), "-loose_arrows +walk");
    let hurt = Villager {
        health: 0.2,
        ..calm
    };
    assert_eq!(step(&world, &mut run, &hurt), "-walk +sit");
}
