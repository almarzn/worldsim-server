//! What a character starts, it finishes, and then it goes back to what it would do otherwise. This
//! is `NoRing`, `NeverStuck` and `NeverForgotten` in `proofs/reaction/Reaction.tla`, on random
//! trees with groups.

use crate::common::{Character, Random, high, inside, names};
use worldsim_core::ai::{Pick, Score, StateDef, Status, Tree, TreeBuilder, Vocabulary};

const STATES: [&str; 8] = ["root", "calm", "2", "3", "4", "5", "6", "7"];
const CALM: usize = 1;
const FACTS: [&str; 2] = ["x", "y"];

struct Node {
    children: Vec<usize>,
    pick: Pick,
    weight: f32,
    on_done: Option<usize>,
    /// Facts, each with the state where it leads when it is high.
    on_when: Vec<(&'static str, usize)>,
}

/// `ending_only`: transitions only name states whose task ends.
fn nodes(random: &mut Random, weights: &[f32], ending_only: bool) -> Vec<Node> {
    let count = random.pick(&[4, 6, 8]);
    let mut children = vec![Vec::new(); count];
    for state in 1..count {
        let mut parents: Vec<_> = (0..state).collect();
        parents.retain(|&parent| parent != CALM);
        children[random.pick(&parents)].push(state);
    }
    let named = |state: &usize| {
        *state != 0 && (!ending_only || *state != CALM && children[*state].is_empty())
    };
    let mut named_by_end: Vec<_> = (0..count).collect();
    named_by_end.retain(named);
    (0..count)
        .map(|state| {
            let mut targets = inside(&children, state);
            targets.retain(named);
            let mut on_when = Vec::new();
            for _ in 0..2 {
                if state != CALM && !targets.is_empty() && random.chance(45) {
                    on_when.push((random.pick(&FACTS), random.pick(&targets)));
                }
            }
            let keep_bonus = Score::new(random.pick(&[0.0, 0.3]));
            Node {
                children: children[state].clone(),
                pick: random.pick(&[Pick::First, Pick::Best { keep_bonus }]),
                weight: if state == CALM {
                    1.0
                } else {
                    random.pick(weights)
                },
                on_done: (state > CALM && random.chance(50)).then(|| random.pick(&named_by_end)),
                on_when,
            }
        })
        .collect()
}

fn describe(nodes: &[Node], state: usize, ends_lead: bool) -> StateDef {
    let node = &nodes[state];
    let name = STATES[state];
    let children = node.children.iter();
    let children: Vec<_> = children.map(|&c| describe(nodes, c, ends_lead)).collect();
    let def = if children.is_empty() {
        StateDef::leaf(name).task(name)
    } else {
        StateDef::group(name, node.pick, children)
    };
    let mut def = def.utility(worldsim_core::ai::Utility::<&str>::new(
        Score::new(node.weight),
        Vec::new(),
    ));
    for &(fact, target) in &node.on_when {
        def = def.on_when([high(fact)], STATES[target]);
    }
    match node.on_done.filter(|_| ends_lead) {
        Some(target) => def.on_done(STATES[target]),
        None => def,
    }
}

fn at<'a>(tree: &'a Tree, character: &Character) -> &'a str {
    tree.name(*character.run.path().last().unwrap()).unwrap()
}

/// A character whose tasks last a given number of ticks. Those of `calm` never end.
struct Actor {
    character: Character,
    lasts: Vec<u64>,
    ticks: Vec<u64>,
}

impl Actor {
    fn new(names: &Vocabulary, random: &mut Random) -> Self {
        let mut lasts: Vec<_> = STATES.map(|_| random.pick(&[1, 2, 3, 30])).to_vec();
        lasts[CALM] = u64::MAX;
        Self {
            character: Character::new(names),
            lasts,
            ticks: vec![0; STATES.len()],
        }
    }

    fn step(&mut self, tree: &Tree) {
        for state in CALM..STATES.len() {
            // What runs now is ticked once more. A task that starts is ticked for the first time.
            let ends = self.ticks[state] + 1 >= self.lasts[state];
            let status = if ends { Status::Done } else { Status::Running };
            self.character.result(STATES[state], status);
        }
        let changes = self.character.step(tree);
        for state in CALM..STATES.len() {
            let started = changes
                .split(' ')
                .any(|c| c.strip_prefix('+') == Some(STATES[state]));
            self.ticks[state] = if at(tree, &self.character) != STATES[state] {
                0
            } else if started {
                1
            } else {
                self.ticks[state] + 1
            };
        }
    }
}

/// Two reasons to be in the same place count too: once both are gone, nothing keeps the character.
#[test]
fn once_every_condition_has_stopped_a_character_is_where_a_new_one_goes() {
    let names = names(&STATES);
    let mut led = 0;
    for seed in 0..6_000 {
        let mut random = Random(seed * 0x9E37_79B9 + 5);
        let nodes = nodes(&mut random, &[1.0, 0.8, 0.6], false);
        let root = describe(&nodes, 0, false);
        let tree = TreeBuilder::new(&names, root).build().unwrap();
        let mut character = Character::new(&names);
        character.step(&tree);
        let new = at(&tree, &character).to_owned();
        for _ in 0..8 {
            character.set(random.pick(&FACTS), random.pick(&[0.0, 1.0]));
            for _ in 0..random.pick(&[1, 10, 30]) {
                character.step(&tree);
            }
            led += u32::from(at(&tree, &character) != new);
        }
        for fact in FACTS {
            character.set(fact, 0.0);
        }
        for _ in 0..=2 * Tree::LINGER {
            character.step(&tree);
        }
        assert_eq!(at(&tree, &character), new, "tree {seed}");
    }
    assert!(led > 6_000, "conditions led {led} times");
}

/// Every condition holds for ever, and leads to states that end. Each one on the root has its turn,
/// no sequence starts again for ever, and the character is back at rest, which is the best state.
#[test]
fn conditions_that_hold_for_ever_all_have_their_turn_then_the_character_rests() {
    let names = names(&STATES);
    let mut served = 0;
    for seed in 0..6_000 {
        let mut random = Random(seed * 0x9E37_79B9 + 11);
        let mut nodes = nodes(&mut random, &[0.8, 0.6], true);
        for node in &mut nodes {
            if matches!(node.pick, Pick::First) {
                node.pick = Pick::Best {
                    keep_bonus: Score::ZERO,
                };
            }
        }
        // Rest has to be beside what the root leads to.
        if !nodes[0].children.contains(&CALM) {
            continue;
        }
        let root = describe(&nodes, 0, true);
        let Ok(tree) = TreeBuilder::new(&names, root).build() else {
            continue;
        };
        let mut actor = Actor::new(&names, &mut random);
        for fact in FACTS {
            actor.character.set(fact, 1.0);
        }
        let mut visited = vec![0; STATES.len()];
        for _ in 0..300 {
            actor.step(&tree);
            for (state, visits) in visited.iter_mut().enumerate() {
                *visits += u32::from(at(&tree, &actor.character) == STATES[state]);
            }
        }
        for &(_, target) in &nodes[0].on_when {
            assert!(visited[target] > 0, "tree {seed} never leads to {target}");
            served += 1;
        }
        for _ in 0..50 {
            assert_eq!(at(&tree, &actor.character), "calm", "tree {seed}");
            actor.step(&tree);
        }
    }
    assert!(served > 2_000, "{served} conditions had their turn");
}
