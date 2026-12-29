//! The story of `proofs/ai-save/AiSave.tla` on random trees, with what the model leaves out:
//! groups inside groups, several tasks per state, conditions, events and failures.

use crate::common::{Random, inside, scored_by};
use worldsim_core::Keep;
use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Condition, FactId, Facts, Input, Pick, Run, Saved, Score, StateDef, Status, TaskId, Tasks,
    Tree, TreeBuilder, Vocabulary,
};

const TREES: u64 = 2_000;
const TICKS: u64 = 30;
const FACTS: [&str; 3] = ["x", "y", "z"];

struct Shape {
    children: Vec<Vec<usize>>,
    /// The state that has one more task in the second version of the tree. The root has one more
    /// condition there.
    changes: usize,
}

fn shape(random: &mut Random) -> Shape {
    let count = random.pick(&[1, 3, 6, 10]);
    let mut children = vec![Vec::new(); count];
    let mut depths = vec![1];
    for state in 1..count {
        let parents: Vec<_> = (0..state).filter(|&s| depths[s] < 5).collect();
        let parent = random.pick(&parents);
        children[parent].push(state);
        depths.push(depths[parent] + 1);
    }
    let changes = random.pick(&(0..count).collect::<Vec<_>>());
    Shape { children, changes }
}

fn describe(shape: &Shape, state: usize, random: &mut Random, second: bool) -> StateDef {
    let children = &shape.children[state];
    let mut def = if children.is_empty() {
        StateDef::leaf(state.to_string())
    } else {
        let best = Pick::Best {
            keep_bonus: Score::new(random.pick(&[0.0, 0.2])),
        };
        let pick = random.pick(&[Pick::First, best]);
        let children: Vec<_> = children
            .iter()
            .map(|&child| describe(shape, child, random, second))
            .collect();
        StateDef::group(state.to_string(), pick, children)
    };
    for task in ["one", "two"] {
        if random.chance(60) {
            def = def.task(format!("{state} {task}"));
        }
    }
    if second && state == shape.changes {
        def = def.task("new");
    }
    if second && state == 0 && !children.is_empty() {
        // It comes before the conditions that both versions have.
        def = def.on_when([Condition::AtLeast("x", 0.6)], children[0].to_string());
    }

    let condition = |random: &mut Random| {
        let fact = random.pick(&FACTS);
        if random.chance(50) {
            Condition::AtLeast(fact, 0.3)
        } else {
            Condition::AtMost(fact, 0.7)
        }
    };
    if state != 0 && random.chance(35) {
        def = def.when(condition(random));
    }
    if random.chance(70) {
        def = def.utility(scored_by(random.pick(&FACTS)));
    }
    let states: Vec<_> = (0..shape.children.len()).collect();
    let target = |random: &mut Random| random.pick(&states).to_string();
    if random.chance(35) {
        def = def.on_done(target(random));
    }
    if random.chance(25) {
        def = def.on_failed(target(random));
    }
    if random.chance(35) {
        let event = random.pick(&["go", "jump"]);
        def = def.on_event(event, target(random));
    }
    if random.chance(20) {
        let target = random.pick(&inside(&shape.children, state));
        def = def.on_when([condition(random)], target.to_string());
    }
    def
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Did {
    Start(TaskId),
    End(TaskId),
    Forget(TaskId),
}

#[derive(Clone, Default)]
struct Life {
    run: Run,
    active: Vec<TaskId>,
    did: Vec<Did>,
}

struct Universe<'a> {
    names: &'a Vocabulary,
    active: &'a mut Vec<TaskId>,
    did: &'a mut Vec<Did>,
    resumed: Vec<TaskId>,
    seed: u64,
}

impl Tasks for Universe<'_> {
    fn forget_all(&mut self) {
        self.did.extend(self.active.drain(..).map(Did::Forget));
    }

    fn enter(&mut self, task: TaskId) {
        assert!(!self.active.contains(&task), "started twice");
        self.active.push(task);
        self.did.push(Did::Start(task));
    }

    fn resume(&mut self, task: TaskId) {
        self.resumed.push(task);
        assert!(self.active.starts_with(&self.resumed), "never started");
    }

    /// The answer depends on the task and the tick only, so that both lives get the same.
    fn tick(&mut self, task: TaskId) -> Status {
        assert!(self.active.contains(&task), "not active");
        let name = self.names.tasks.name(task).unwrap();
        let mix = |seed: u64, byte: u8| (seed ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        match Random(name.bytes().fold(self.seed, mix) | 1).next() % 6 {
            0 => Status::Done,
            1 => Status::Failed,
            _ => Status::Running,
        }
    }

    fn exit(&mut self, task: TaskId) {
        assert_eq!(self.active.pop(), Some(task), "ended twice or too early");
        self.did.push(Did::End(task));
    }
}

struct Sheet([(FactId, f32); 3]);

impl Facts for Sheet {
    fn number(&self, fact: FactId) -> f32 {
        self.0.iter().find(|(f, _)| *f == fact).map_or(0.0, |v| v.1)
    }
}

/// What the store holds: the AI and the world of the same tick, and the twin at that tick.
#[derive(Clone)]
struct Record {
    saved: Saved,
    life: Life,
    twin: Life,
}

impl Record {
    fn new(tree: &Tree, life: &Life, twin: &Life) -> Self {
        Self {
            saved: tree.save(&life.run),
            life: life.clone(),
            twin: twin.clone(),
        }
    }

    /// The character on a server that runs `tree`, and its twin. Both start again from the top
    /// when `tree` cannot resume the character. Also returns whether it could.
    fn load(&self, tree: &Tree) -> (Life, Life, bool) {
        let (mut life, mut twin) = (self.life.clone(), self.twin.clone());
        let restored = tree.restore(&Saved::found(self.saved.keep().as_ref()).unwrap());
        let resumes = restored.is_ok();
        if !resumes {
            twin.run = Run::default();
        }
        life.run = restored.unwrap_or_default();
        (life, twin, resumes)
    }
}

#[derive(Default)]
struct Count {
    resumed: u32,
    started_over: u32,
    busy: u32,
}

fn play(seed: u64, count: &mut Count) {
    let mut random = Random(seed * 0x9E37_79B9 + 1);
    let shape = shape(&mut random);
    let mut names = Vocabulary::default();
    let facts = FACTS.map(|f| names.facts.declare(f).unwrap());
    let events = ["go", "jump"].map(|event| names.events.declare(event).unwrap());
    names.tasks.declare("new").unwrap();
    for state in 0..shape.children.len() {
        for task in ["one", "two"] {
            names.tasks.declare(format!("{state} {task}")).unwrap();
        }
    }
    let seed = random.next();
    let versions = [false, true].map(|second| {
        let root = describe(&shape, 0, &mut Random(seed), second);
        let builder = TreeBuilder::new(&names, root).allow_rings();
        builder.build().unwrap()
    });

    let mut tree = &versions[0];
    let (mut life, mut twin) = (Life::default(), Life::default());
    let mut stored = Record::new(tree, &life, &twin);
    let mut stored_by = tree;
    let mut sheet = Sheet(facts.map(|f| (f, 0.5)));
    for tick in 0..TICKS {
        let (saves, loads) = random.pick(&[
            (false, false),
            (false, false),
            (true, false),
            (true, true),
            (false, true),
        ]);
        if saves {
            stored = Record::new(tree, &life, &twin);
            stored_by = tree;
        }
        if loads {
            let before = tree;
            tree = random.pick(&[&versions[0], &versions[1]]);
            let resumes;
            (life, twin, resumes) = stored.load(tree);
            assert!(resumes || !std::ptr::eq(before, tree) || !saves);
            if resumes {
                let kept = tree.save(&life.run);
                let mut expected = stored.saved.clone();
                if std::ptr::eq(tree, &raw const versions[0]) {
                    // Only the condition that this version does not have can be dropped.
                    let dropped = expected.conditions.iter().position(|condition| {
                        condition.state == "0" && !kept.conditions.contains(condition)
                    });
                    if let Some(dropped) = dropped {
                        expected.conditions.remove(dropped);
                        for errand in &mut expected.errands {
                            errand.why = errand.why.map(|why| why - usize::from(why > dropped));
                        }
                    }
                }
                assert_eq!(kept, expected, "tree {seed}, tick {tick}");
                // The twin never leaves its server, so a new version of the tree is not for it.
                if !std::ptr::eq(stored_by, tree) {
                    twin.run = life.run.clone();
                }
                count.resumed += 1;
            } else {
                count.started_over += 1;
            }
            // The next crash loads what this server wrote on arrival.
            stored = Record::new(tree, &life, &twin);
            stored_by = tree;
        }

        if random.chance(50) {
            let changed = random.pick(&[0, 1, 2]);
            sheet.0[changed].1 = random.unit();
        }
        let input = Input {
            now: Tick(tick),
            facts: &sheet,
            events: random.pick(&[&events[..], &events[..1], &events[1..], &[], &[], &[]]),
        };
        let answers = random.next();
        for Life { run, active, did } in [&mut life, &mut twin] {
            let mut universe = Universe {
                names: &names,
                active,
                did,
                resumed: Vec::new(),
                seed: answers,
            };
            tree.step(run, &input, &mut universe);
        }
        assert_eq!(life.did, twin.did, "tree {seed}, tick {tick}");
        assert_eq!(
            tree.save(&life.run),
            tree.save(&twin.run),
            "tree {seed}, tick {tick}"
        );
        count.busy += u32::from(!tree.save(&life.run).errands.is_empty());
    }
}

#[test]
fn a_moved_character_lives_like_its_twin_on_random_trees() {
    let mut count = Count::default();
    for seed in 0..TREES {
        play(seed, &mut count);
    }
    // Every part of the story happened often.
    assert!(count.resumed > 10_000, "{} resumed", count.resumed);
    assert!(
        count.started_over > 1_000,
        "{} started over",
        count.started_over
    );
    assert!(count.busy > 5_000, "{} ticks on an errand", count.busy);
}
