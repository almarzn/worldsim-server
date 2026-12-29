//! The story of `proofs/ai-save/AiSave.tla`, played on the real code in every order.
//!
//! A character is moved, saved and loaded after a crash. A twin lives through the same ticks
//! without leaving its server. What tasks did to the world must be the same for both.

use crate::common::{names, scored_by};
use worldsim_core::Keep;
use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, FactId, Facts, Input, Pick, Run, Saved, Score, Script, StateDef, Status, TaskId, Tasks,
    TreeBuilder,
};

const TICKS: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Did {
    Start(TaskId),
    End(TaskId),
}

/// A character, and all that its tasks did to the world.
#[derive(Clone, Default)]
struct Life {
    run: Run,
    did: Vec<Did>,
}

struct Universe<'a> {
    did: &'a mut Vec<Did>,
    done: bool,
}

impl Tasks for Universe<'_> {
    fn forget_all(&mut self) {
        assert_eq!(
            self.did,
            &[],
            "only a new character starts from the top here"
        );
    }

    fn enter(&mut self, task: TaskId) {
        self.did.push(Did::Start(task));
    }

    fn resume(&mut self, task: TaskId) {
        assert_eq!(self.did.last(), Some(&Did::Start(task)), "not active");
    }

    fn tick(&mut self, _: TaskId) -> Status {
        if self.done {
            Status::Done
        } else {
            Status::Running
        }
    }

    fn exit(&mut self, task: TaskId) {
        self.did.push(Did::End(task));
    }
}

/// `x` is the higher of `x` and `y`, or the lower.
struct Scores {
    x: FactId,
    x_is_best: bool,
}

impl Facts for Scores {
    fn number(&self, fact: FactId) -> f32 {
        if (fact == self.x) == self.x_is_best {
            0.9
        } else {
            0.3
        }
    }
}

/// What the store holds: the AI and the world of the same tick, and the twin at that tick.
#[derive(Clone)]
struct Record {
    saved: Saved,
    did: Vec<Did>,
    twin: Life,
}

/// What happens to the character before a tick.
#[derive(Clone, Copy)]
enum Fate {
    Stays,
    Saves,
    Moves,
    Crashes,
}

fn record(ai: &dyn Ai, life: &Life, twin: &Life) -> Record {
    Record {
        saved: ai.save(&life.run),
        did: life.did.clone(),
        twin: twin.clone(),
    }
}

fn load(ai: &dyn Ai, record: &Record) -> Life {
    Life {
        run: ai
            .restore(&Saved::found(record.saved.keep().as_ref()).unwrap())
            .unwrap(),
        did: record.did.clone(),
    }
}

/// Plays every sequence of inputs and fates from here, and returns how many there are.
fn play(ai: &dyn Ai, x: FactId, tick: u32, life: &Life, twin: &Life, stored: &Record) -> u32 {
    if tick == TICKS {
        return 1;
    }
    let mut played = 0;
    for fate in [Fate::Stays, Fate::Saves, Fate::Moves, Fate::Crashes] {
        let (mut life, mut twin, mut stored) = (life.clone(), twin.clone(), stored.clone());
        match fate {
            Fate::Stays => {}
            Fate::Saves => stored = record(ai, &life, &twin),
            Fate::Moves => {
                stored = record(ai, &life, &twin);
                life = load(ai, &stored);
            }
            Fate::Crashes => {
                life = load(ai, &stored);
                twin = stored.twin.clone();
            }
        }
        for (x_is_best, done) in [(true, true), (true, false), (false, true), (false, false)] {
            let (mut life, mut twin) = (life.clone(), twin.clone());
            for Life { run, did } in [&mut life, &mut twin] {
                let input = Input {
                    now: Tick(tick.into()),
                    facts: &Scores { x, x_is_best },
                    events: &[],
                };
                ai.step(run, &input, &mut Universe { did, done });
            }
            assert_eq!(life.did, twin.did, "at tick {tick}");
            assert_eq!(ai.save(&life.run), ai.save(&twin.run), "at tick {tick}");
            played += play(ai, x, tick + 1, &life, &twin, &stored);
        }
    }
    played
}

#[test]
fn moves_saves_and_crashes_change_nothing_in_any_order() {
    let names = names(&["a", "b"]);
    let x = names.facts.get("x").unwrap();
    let best = Pick::Best {
        keep_bonus: Score::ZERO,
    };
    let a = StateDef::leaf("a").task("a").utility(scored_by("x"));
    let b = StateDef::leaf("b").task("b").utility(scored_by("y"));
    let tree = TreeBuilder::new(&names, StateDef::group("root", best, [a.on_done("b"), b]))
        .build()
        .unwrap();
    let tasks = ["a", "b"].map(|t| names.tasks.get(t).unwrap());
    let script = Script::new(&names.tasks, tasks).unwrap();

    let start = Life::default();
    for ai in [&tree as &dyn Ai, &script] {
        let stored = record(ai, &start, &start);
        // Four fates and four inputs at each tick.
        assert_eq!(play(ai, x, 0, &start, &start, &stored), 16_u32.pow(TICKS));
    }
}
