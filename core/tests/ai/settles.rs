//! While nothing changes around a character, it settles: no state keeps ending and starting. This
//! is `Settles` in `proofs/state-tree/StateTree.tla`, on random trees up to 8 levels deep.
//!
//! Conditions lead from the root, and from one other state. Two states that lead to each other take
//! turns, as `StateDef::on_when` says, so these trees have none.

use crate::common::{Character, Random, names, scored_by};
use worldsim_core::ai::{Condition, Pick, Score, StateDef, TreeBuilder};

const TREES: u64 = 20_000;
const FACTS: [&str; 3] = ["x", "y", "z"];

struct Shape {
    children: Vec<Vec<usize>>,
    /// The state that has conditions of its own that lead elsewhere, beside the root.
    leads: usize,
}

fn shape(random: &mut Random) -> Shape {
    let count = random.pick(&[4, 8, 16]);
    let mut children = vec![Vec::new(); count];
    let mut depths = vec![1];
    for state in 1..count {
        let parents: Vec<_> = (0..state).filter(|&s| depths[s] < 8).collect();
        let parent = random.pick(&parents);
        children[parent].push(state);
        depths.push(depths[parent] + 1);
    }
    let leads = random.pick(&(0..count).collect::<Vec<_>>());
    Shape { children, leads }
}

fn condition(random: &mut Random) -> Condition<&'static str> {
    let fact = random.pick(&FACTS);
    if random.chance(50) {
        Condition::AtLeast(fact, 0.3)
    } else {
        Condition::AtMost(fact, 0.7)
    }
}

fn describe(shape: &Shape, state: usize, random: &mut Random) -> StateDef {
    let name = state.to_string();
    let children: Vec<_> = shape.children[state]
        .iter()
        .map(|&child| describe(shape, child, random))
        .collect();
    let mut def = if children.is_empty() {
        StateDef::leaf(&name).task(&name)
    } else {
        let keep_bonus = Score::new(random.pick(&[0.0, 0.2]));
        let pick = random.pick(&[Pick::First, Pick::Best { keep_bonus }]);
        StateDef::group(&name, pick, children)
    };
    if state != 0 && random.chance(50) {
        def = def.when(condition(random));
    }
    def = def.utility(scored_by(random.pick(&FACTS)));
    if state == 0 || state == shape.leads {
        for _ in 0..random.pick(&[0, 1, 2, 3]) {
            let target = random.next() % u64::try_from(shape.children.len()).unwrap();
            def = def.on_when([condition(random)], target.to_string());
        }
    }
    def
}

#[test]
fn a_character_settles_while_nothing_changes_around_it() {
    let tasks: Vec<_> = (0..16).map(|task| task.to_string()).collect();
    let names = names(&tasks.iter().map(String::as_str).collect::<Vec<_>>());
    let mut moved_later = 0;
    for seed in 0..TREES {
        let mut random = Random(seed * 0x9E37_79B9 + 1);
        let shape = shape(&mut random);
        let root = describe(&shape, 0, &mut random);
        let tree = TreeBuilder::new(&names, root).build().unwrap();
        let mut character = Character::new(&names);
        // The facts change three times, then the character has a few steps to settle.
        for _ in 0..3 {
            for fact in FACTS {
                character.set(fact, random.unit());
            }
            for step in 0..8 {
                let changed = !character.step(&tree).is_empty();
                moved_later += u32::from(changed && step > 0);
            }
            assert_eq!(character.step(&tree), "", "tree {seed} never settles");
        }
    }
    assert!(moved_later > 500, "{moved_later} steps after the first one");
}
