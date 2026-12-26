#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

use std::num::{NonZeroU32, NonZeroUsize};

use worldsim_core::ai::{
    Ai, Input, Memory, Retention, Run, Score, Status, TaskId, Tasks, Trace, Vocabulary,
};
use worldsim_core::{EntityId, Tick, Vec3};
use worldsim_urban_rules::{Person, Someone, Threat, Urban};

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

fn step_at(world: &Urban, run: &mut Run, person: &Person, now: u64) -> String {
    let facts = world.facts(person, Tick(now));
    let input = Input {
        now: Tick(now),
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

fn step(world: &Urban, run: &mut Run, person: &Person) -> String {
    step_at(world, run, person, 0)
}

fn unthreatened(half_life: u32) -> Person {
    let retention = Retention::new(
        NonZeroU32::new(half_life).unwrap(),
        Score::new(0.1),
        NonZeroUsize::new(4).unwrap(),
    )
    .unwrap();
    Person {
        memory: Memory::new(retention),
        rumors: Memory::new(retention),
        courage: 0.9,
        health: 1.0,
    }
}

/// Learns of one very dangerous person, 20 metres away, at `at`.
fn threaten(person: &mut Person, at: u64) {
    person.memory.learn(Trace {
        subject: Someone(EntityId(1)),
        known: Threat {
            danger: Score::ONE,
            distance: 20.0,
            place: Vec3::default(),
        },
        at: Tick(at),
        certainty: Score::ONE,
    });
}

fn threatened() -> Person {
    let mut person = unthreatened(100);
    threaten(&mut person, 0);
    person
}

#[test]
fn the_person_matters() {
    let world = Urban::new().unwrap();
    let fearful = Person {
        courage: 0.1,
        ..threatened()
    };
    assert_eq!(step(&world, &mut Run::default(), &threatened()), "+fight");
    assert_eq!(step(&world, &mut Run::default(), &fearful), "+flee");
}

#[test]
fn the_situation_matters() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let mut person = threatened();
    assert_eq!(step(&world, &mut run, &person), "+fight");
    person.health = 0.05;
    assert_eq!(step(&world, &mut run, &person), "-fight +flee");
}

#[test]
fn a_threat_interrupts_calm_and_calm_returns_after_it() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let mut person = unthreatened(100);
    assert_eq!(step_at(&world, &mut run, &person, 0), "+stroll");
    threaten(&mut person, 1);
    assert_eq!(step_at(&world, &mut run, &person, 1), "-stroll +fight");
    assert_eq!(step_at(&world, &mut run, &person, 102), "-fight +stroll");
    person.health = 0.2;
    assert_eq!(step_at(&world, &mut run, &person, 103), "-stroll +rest");
}

#[test]
fn a_threat_out_of_sight_is_not_forgotten_at_once() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let person = threatened();
    assert_eq!(step_at(&world, &mut run, &person, 0), "+fight");
    // The certainty is the tree's limit of 0.5 after one half-life, and below it one tick later.
    for now in 1..=100 {
        assert_eq!(step_at(&world, &mut run, &person, now), "", "at {now}");
    }
    assert_eq!(step_at(&world, &mut run, &person, 101), "-fight +stroll");
}

#[test]
fn a_stubborn_person_stays_threatened_four_times_longer() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let mut person = unthreatened(400);
    threaten(&mut person, 0);
    assert_eq!(step_at(&world, &mut run, &person, 0), "+fight");
    assert_eq!(step_at(&world, &mut run, &person, 101), "");
    assert_eq!(step_at(&world, &mut run, &person, 400), "");
    assert_eq!(step_at(&world, &mut run, &person, 401), "-fight +stroll");
}

#[test]
fn a_new_sighting_starts_the_threat_again() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let mut person = threatened();
    assert_eq!(step_at(&world, &mut run, &person, 0), "+fight");
    threaten(&mut person, 80);
    assert_eq!(step_at(&world, &mut run, &person, 180), "");
    assert_eq!(step_at(&world, &mut run, &person, 181), "-fight +stroll");
}

#[test]
fn the_distance_is_that_of_the_worst_threat() {
    let world = Urban::new().unwrap();
    let mut person = unthreatened(100);
    person.courage = 0.5;
    let mut learn = |subject, danger, distance| {
        person.memory.learn(Trace {
            subject: Someone(EntityId(subject)),
            known: Threat {
                danger: Score::new(danger),
                distance,
                place: Vec3::default(),
            },
            at: Tick(0),
            certainty: Score::ONE,
        });
    };
    // Near, this person fights. Far, it flees.
    learn(1, 0.6, 0.0);
    learn(2, 0.9, 100.0);
    assert_eq!(step(&world, &mut Run::default(), &person), "+flee");
    person.memory.learn(Trace {
        subject: Someone(EntityId(3)),
        known: Threat {
            danger: Score::ONE,
            distance: 0.0,
            place: Vec3::default(),
        },
        at: Tick(0),
        certainty: Score::ONE,
    });
    assert_eq!(step(&world, &mut Run::default(), &person), "+fight");
}

#[test]
fn the_threat_is_the_danger_times_the_certainty() {
    let world = Urban::new().unwrap();
    let mut run = Run::default();
    let mut person = unthreatened(100);
    let learn = |person: &mut Person, subject, danger, distance, at| {
        person.memory.learn(Trace {
            subject: Someone(EntityId(subject)),
            known: Threat {
                danger: Score::new(danger),
                distance,
                place: Vec3::default(),
            },
            at: Tick(at),
            certainty: Score::ONE,
        });
    };
    // 0.8 * 2^(-67/100) is 0.503, and 0.8 * 2^(-68/100) is 0.499.
    learn(&mut person, 1, 0.8, 0.0, 0);
    assert_eq!(step_at(&world, &mut run, &person, 0), "+fight");
    assert_eq!(step_at(&world, &mut run, &person, 67), "");
    assert_eq!(step_at(&world, &mut run, &person, 68), "-fight +stroll");
    // At 100, the first is worth 0.4: the second, far away, is now the worst.
    learn(&mut person, 2, 0.6, 100.0, 100);
    person.courage = 0.5;
    assert_eq!(step_at(&world, &mut run, &person, 100), "-stroll +flee");
}
