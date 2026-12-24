//! Rule 23: the same seed gives the same run.

use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Condition, Consideration, Curve, FactId, Facts, Input, Pick, Run, Score, StateDef, Status,
    TaskId, Tasks, TreeBuilder, Utility, Vocabulary,
};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn unit(&mut self) -> f32 {
        f32::from(u16::try_from(self.next() % 1001).unwrap()) / 1000.0
    }
}

struct Sheet([(FactId, f32); 3]);

impl Facts for Sheet {
    fn number(&self, fact: FactId) -> f32 {
        self.0.iter().find(|(f, _)| *f == fact).map_or(0.0, |v| v.1)
    }
}

/// Every state has its own task, so hashing the tasks entered hashes the states entered.
struct Hashing<'a> {
    hash: &'a mut u64,
    entered: &'a mut u64,
    random: &'a mut Random,
    names: &'a Vocabulary,
}

impl Tasks for Hashing<'_> {
    fn enter(&mut self, task: TaskId) {
        for byte in self.names.tasks.name(task).unwrap().bytes() {
            *self.hash = (*self.hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
        *self.entered += 1;
    }

    fn tick(&mut self, _: TaskId) -> Status {
        match self.random.next() % 20 {
            0 => Status::Done,
            1 => Status::Failed,
            _ => Status::Running,
        }
    }

    fn resume(&mut self, _: TaskId) {}

    fn exit(&mut self, _: TaskId) {}
}

/// The hash of all states entered, and how many there were.
fn simulate(seed: u64) -> (u64, u64) {
    let mut names = Vocabulary::default();
    let facts = ["x", "y", "z"].map(|f| names.facts.declare(f).unwrap());
    let go = names.events.declare("go").unwrap();
    for state in ["root", "g", "a", "b", "h", "c", "d"] {
        names.tasks.declare(state).unwrap();
    }
    let state = |name: &str| StateDef::leaf(name).task(name);
    let by = |fact, from, to| {
        Utility::new(
            Score::ONE,
            vec![Consideration::new(fact, from, to, Curve::Smooth)],
        )
    };
    let best = Pick::Best {
        keep_bonus: Score::new(0.1),
    };
    let g = StateDef::group(
        "g",
        best,
        [
            state("a").utility(by("x", 0.0, 1.0)).on_done("h"),
            state("b").utility(by("y", 0.0, 1.0)),
        ],
    )
    .task("g")
    .utility(by("z", 1.0, 0.0));
    let h = StateDef::group(
        "h",
        Pick::First,
        [
            state("c").when(Condition::AtLeast("x", 0.5)).on_done("d"),
            state("d").when(Condition::AtMost("y", 0.8)),
        ],
    )
    .task("h")
    .utility(by("z", 0.0, 1.0))
    .on_event("go", "g")
    .on_failed("g");
    let root = StateDef::group("root", best, [g, h]).task("root");
    let tree = TreeBuilder::new(&names, root).build().unwrap();

    let mut random = Random(seed);
    let mut characters: Vec<(Run, Sheet)> = (0..200)
        .map(|_| {
            let sheet = Sheet(facts.map(|f| (f, random.unit())));
            (Run::default(), sheet)
        })
        .collect();

    let (mut hash, mut entered) = (0xcbf2_9ce4_8422_2325_u64, 0);
    for tick in 0..2000 {
        for (run, sheet) in &mut characters {
            if random.next().is_multiple_of(10) {
                let changed = usize::try_from(random.next() % 3).unwrap();
                sheet.0[changed].1 = random.unit();
            }
            let events = [go];
            let input = Input {
                now: Tick(tick),
                facts: sheet,
                events: if random.next().is_multiple_of(50) {
                    &events
                } else {
                    &[]
                },
            };
            let mut tasks = Hashing {
                hash: &mut hash,
                entered: &mut entered,
                random: &mut random,
                names: &names,
            };
            tree.step(run, &input, &mut tasks);
        }
    }
    (hash, entered)
}

#[test]
fn the_same_seed_enters_the_same_states() {
    let first = simulate(7);
    assert_eq!(simulate(7), first);
    assert_ne!(simulate(8).0, first.0);
    assert!(first.1 > 10_000, "only {} states entered", first.1);
}
