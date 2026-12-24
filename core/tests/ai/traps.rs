//! Trees that would keep a character from ever choosing are refused when they are built.
//!
//! The last two tests play random trees: nothing is forgotten in a tree that was accepted, and
//! each tree that was refused can really forget a state.

use crate::common::{Character, Random, high, names, scored_by};
use worldsim_core::ai::{
    Condition, Pick, Score, StateDef, Status, Tree, TreeBuilder, TreeError, Utility, Vocabulary,
};

const BEST: Pick = Pick::Best {
    keep_bonus: Score::ZERO,
};

fn build(root: StateDef) -> Result<Tree, TreeError> {
    TreeBuilder::new(&names(&["a", "b", "c", "d", "flee", "calm"]), root).build()
}

fn leaf(name: &str) -> StateDef {
    StateDef::leaf(name).task(name)
}

fn best(name: &str, children: impl IntoIterator<Item = StateDef>) -> StateDef {
    StateDef::group(name, BEST, children)
}

fn low(fact: &str) -> Condition<&str> {
    Condition::AtMost(fact, 0.4)
}

/// Why the tree is refused. A ring can be told from any of its states, so they are sorted.
fn refused(root: StateDef) -> Option<TreeError> {
    let mut error = build(root).err()?;
    if let TreeError::RingBesideOthers { ring, .. } = &mut error {
        ring.sort();
    }
    Some(error)
}

fn outside(state: &str, target: &str) -> TreeError {
    TreeError::ConditionLeadsOutside {
        state: state.to_owned(),
        target: target.to_owned(),
    }
}

fn ring(ring: &[&str], forgotten: &str) -> TreeError {
    TreeError::RingBesideOthers {
        ring: ring.iter().map(ToString::to_string).collect(),
        forgotten: forgotten.to_owned(),
    }
}

#[test]
fn a_condition_that_leads_outside_its_state_is_named() {
    let mutual = best(
        "root",
        [
            leaf("a").on_when([high("x")], "b"),
            leaf("b").on_when([high("y")], "a"),
        ],
    );
    assert_eq!(refused(mutual), Some(outside("a", "b")));

    let inside = best("g", [leaf("a"), leaf("b")]).on_when([high("x")], "c");
    assert_eq!(
        refused(best("root", [inside, leaf("c")])),
        Some(outside("g", "c"))
    );
    let around = best("g", [leaf("a").on_when([high("x")], "g"), leaf("b")]);
    assert_eq!(
        refused(best("root", [around, leaf("c")])),
        Some(outside("a", "g"))
    );
}

#[test]
fn a_condition_can_lead_anywhere_inside_its_state() {
    let g = best("g", [leaf("a"), leaf("b")]).on_when([high("x")], "b");
    let root = best("root", [g, leaf("c").on_when([high("y")], "c")]);
    let root = root.on_when([high("z")], "a").on_when([high("y")], "c");
    assert_eq!(refused(root), None);
}

#[test]
fn a_ring_beside_another_state_is_named_with_the_state_it_forgets() {
    let pair = || [leaf("a").on_done("b"), leaf("b").on_done("a")];
    let beside = |mut states: Vec<StateDef>| {
        states.push(leaf("flee"));
        states
    };
    assert_eq!(
        refused(best("root", beside(pair().into()))),
        Some(ring(&["a", "b"], "flee"))
    );
    let first = StateDef::group("root", Pick::First, beside(pair().into()));
    assert_eq!(refused(first), Some(ring(&["a", "b"], "flee")));
    let again = vec![leaf("a").on_done("a")];
    assert_eq!(
        refused(best("root", beside(again))),
        Some(ring(&["a"], "flee"))
    );
    let fails = vec![leaf("a").on_done("b"), leaf("b").on_failed("a")];
    assert_eq!(
        refused(best("root", beside(fails))),
        Some(ring(&["a", "b"], "flee"))
    );
}

#[test]
fn a_ring_through_groups_is_found() {
    // The end of `b` goes up to its group, which leads back to `a`.
    let g = best("g", [leaf("b"), leaf("c")]).on_done("a");
    let root = best("root", [leaf("a").on_done("b"), g, leaf("flee")]).utility(always(1.0));
    // As `g` has no task, the end of `b` lets `flee` win. Nothing does so for `c`.
    assert_eq!(refused(root), Some(ring(&["a", "b"], "c")));

    let g = best("g", [leaf("b"), leaf("c")]).task("d").on_done("a");
    let root = best("root", [leaf("a").on_done("g"), g, leaf("flee")]);
    assert_eq!(refused(root), Some(ring(&["a", "g"], "flee")));
}

#[test]
fn a_group_on_the_ring_is_only_compared_if_nothing_keeps_it() {
    // The end of `b` leaves `g`, which leads back into `g` through `a`.
    let children = |g: StateDef| [leaf("a").on_done("b"), g, leaf("flee")];
    let g = || best("g", [leaf("b").on_done("a")]);
    assert_eq!(refused(best("root", children(g()))), None);
    let forgets_flee = Some(ring(&["a", "b"], "flee"));
    assert_eq!(
        refused(best("root", children(g().task("d")))),
        forgets_flee,
        "the task of the group protects it"
    );
    assert_eq!(
        refused(StateDef::group("root", Pick::First, children(g()))),
        forgets_flee,
        "the first open state is only chosen when another one ends"
    );
}

#[test]
fn the_states_of_a_ring_are_named_in_order() {
    let states = [
        leaf("c").on_done("a"),
        leaf("b").on_done("c"),
        leaf("a").on_done("b"),
        leaf("flee"),
    ];
    let Some(TreeError::RingBesideOthers { mut ring, .. }) = build(best("root", states)).err()
    else {
        unreachable!("the ring is accepted");
    };
    let start = ring.iter().position(|state| state == "a").unwrap();
    ring.rotate_left(start);
    assert_eq!(ring, ["a", "b", "c"]);
}

#[test]
fn a_ring_behind_a_state_that_can_close_is_found() {
    let a = leaf("a").on_done("b").on_done("a");
    let root = best("root", [a, leaf("b").when(high("x")), leaf("flee")]);
    assert_eq!(refused(root), Some(ring(&["a"], "b")));
}

#[test]
fn a_state_that_is_never_the_first_open_one_is_on_no_ring() {
    let g = |b| StateDef::group("g", Pick::First, [b, leaf("c").on_done("a")]).task("d");
    let root = |b| best("root", [leaf("a").on_done("g"), g(b), leaf("flee")]);
    assert_eq!(refused(root(StateDef::leaf("b"))), None);
    // It fails, and the next one takes its place.
    assert_eq!(refused(root(leaf("b"))), Some(ring(&["a", "g"], "flee")));
    assert_eq!(refused(root(leaf("b").on_failed("flee"))), None);
    assert_eq!(
        refused(root(StateDef::leaf("b").when(high("x")))),
        Some(ring(&["a", "g"], "flee"))
    );
    // A group closes when a fact brings every score inside it to 0.
    let scored = best("h", [StateDef::leaf("b").utility(scored_by("x"))]);
    assert_eq!(refused(root(scored)), Some(ring(&["a", "g"], "flee")));
    assert_eq!(refused(root(best("h", [StateDef::leaf("b")]))), None);
}

#[test]
fn a_ring_in_a_group_of_its_own_is_accepted_and_left_for_a_better_state() {
    let patrol = best("patrol", [leaf("a").on_done("b"), leaf("b").on_done("a")]);
    let flee = leaf("flee").utility(scored_by("x"));
    let root = best("root", [patrol.utility(always(0.5)), flee]);
    let tree = build(root).unwrap();
    let mut c = Character::new(&names(&["a", "b", "c", "d", "flee", "calm"]));
    c.result("a", Status::Done);
    c.result("b", Status::Done);
    assert_eq!(c.step(&tree), "+a");
    assert_eq!(c.step(&tree), "-a +b");
    assert_eq!(c.step(&tree), "-b +a");
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "-a +flee");
}

#[test]
fn a_ring_that_forgets_nobody_is_accepted() {
    let all = best("root", [leaf("a").on_done("b"), leaf("b").on_done("a")]);
    assert_eq!(refused(all), None);
    // The group that runs around the ring is compared, and so are the states of another group.
    let own = best("g", [leaf("a").on_done("b"), leaf("b").on_done("a")]).task("d");
    let other = best("h", [leaf("c"), leaf("flee")]);
    assert_eq!(refused(best("root", [own, other])), None);
    let ends = [leaf("a").on_done("b"), leaf("b"), leaf("flee")];
    assert_eq!(refused(best("root", ends)), None);
    // `calm` is only open once `a` has closed, so nothing keeps it waiting.
    let apart = [
        leaf("a").when(high("x")).on_done("b"),
        leaf("b").on_done("a"),
        leaf("calm").when(low("x")),
    ];
    assert_eq!(refused(best("root", apart)), None);
}

#[test]
fn a_ring_is_found_even_if_its_states_are_never_open_together() {
    // Shoot while there is ammunition, reload when there is none.
    let root = [
        leaf("a").when(high("x")).on_done("b"),
        leaf("b").when(low("x")).on_done("a"),
        leaf("flee"),
    ];
    assert_eq!(refused(best("root", root)), Some(ring(&["a", "b"], "flee")));
}

#[test]
fn a_ring_can_be_allowed() {
    let root = best("root", [leaf("a").on_done("a"), leaf("flee")]);
    let names = names(&["a", "flee"]);
    assert!(TreeBuilder::new(&names, root).allow_rings().build().is_ok());
}

fn always(score: f32) -> Utility<String> {
    Utility::new(Score::new(score), Vec::new())
}

/// A random tree without conditions, where any task can end and lead anywhere.
struct Shape {
    parents: Vec<usize>,
    pick_first: Vec<bool>,
    tasks: Vec<bool>,
    done: Vec<Option<usize>>,
    failed: Vec<Option<usize>>,
    scores: Vec<f32>,
}

impl Shape {
    fn new(random: &mut Random) -> Self {
        let count = random.pick(&[3, 5, 8, 12]);
        let mut depths = vec![1];
        let mut parents = vec![0];
        for state in 1..count {
            let deep = depths.iter().map(|&depth| depth < 5);
            let deep: Vec<_> = (0..state).zip(deep).filter(|s| s.1).collect();
            parents.push(random.pick(&deep).0);
            depths.push(depths[parents[state]] + 1);
        }
        let all: Vec<_> = (0..count).collect();
        let mut some = |chance: u64| -> Vec<_> {
            let one = |_| random.chance(chance).then(|| random.pick(&all));
            (0..count).map(one).collect()
        };
        let (done, failed) = (some(45), some(30));
        let leaf = |state| !parents[1..].contains(&state);
        Self {
            pick_first: (0..count).map(|_| random.chance(25)).collect(),
            tasks: (0..count).map(|s| leaf(s) || random.chance(30)).collect(),
            scores: (0..count).map(|_| 0.1 + 0.8 * random.unit()).collect(),
            parents,
            done,
            failed,
        }
    }

    fn children(&self, state: usize) -> Vec<usize> {
        let below = 1..self.parents.len();
        below.filter(|&s| self.parents[s] == state).collect()
    }

    fn describe(&self, state: usize) -> StateDef {
        let name = state.to_string();
        let children = self.children(state);
        let mut def = if children.is_empty() {
            StateDef::leaf(&name)
        } else {
            let pick = if self.pick_first[state] {
                Pick::First
            } else {
                BEST
            };
            StateDef::group(&name, pick, children.iter().map(|&c| self.describe(c)))
        };
        if self.tasks[state] {
            def = def.task(&name);
        }
        if let Some(target) = self.done[state] {
            def = def.on_done(target.to_string());
        }
        if let Some(target) = self.failed[state] {
            def = def.on_failed(target.to_string());
        }
        def.utility(always(self.scores[state]))
    }

    fn names(&self) -> Vocabulary {
        let tasks: Vec<_> = (0..self.parents.len()).map(|s| s.to_string()).collect();
        names(&tasks.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

fn active(tree: &Tree, character: &Character) -> Vec<usize> {
    let path = character.run.path().iter();
    let names = path.map(|&state| tree.name(state).unwrap());
    names.map(|name| name.parse().unwrap()).collect()
}

#[test]
fn an_accepted_tree_never_forgets_the_best_state() {
    let (mut accepted, mut refused) = (0, 0);
    for seed in 0..4_000 {
        let mut random = Random(seed * 0x9E37_79B9 + 5);
        let shape = Shape::new(&mut random);
        let names = shape.names();
        let Ok(tree) = TreeBuilder::new(&names, shape.describe(0)).build() else {
            refused += 1;
            continue;
        };
        accepted += 1;
        // The best state of each group that compares scores.
        let groups = (0..shape.parents.len()).filter(|&group| !shape.pick_first[group]);
        let best: Vec<_> = groups
            .filter_map(|group| {
                // Of two equal scores, the first wins.
                let children = shape.children(group).into_iter().rev();
                let best = children.max_by(|&a, &b| shape.scores[a].total_cmp(&shape.scores[b]));
                Some((group, best?))
            })
            .collect();
        let mut waited = vec![0; shape.parents.len()];
        let mut character = Character::new(&names);
        for tick in 0..600 {
            for state in 0..shape.parents.len() {
                let answer = random.pick(&[Status::Running, Status::Done, Status::Failed]);
                character.result(&state.to_string(), answer);
            }
            character.step(&tree);
            let path = active(&tree, &character);
            for &(group, best) in &best {
                let waits = path.contains(&group) && !path.contains(&best);
                waited[best] = if waits { waited[best] + 1 } else { 0 };
                assert!(waited[best] < 150, "tree {seed}, tick {tick}: {best} waits");
            }
        }
    }
    assert!(accepted > 1_000 && refused > 1_000, "{accepted}, {refused}");
}

#[test]
fn a_refused_tree_can_forget_the_state_it_names() {
    let mut count = 0;
    for seed in 0..1_500 {
        let mut random = Random(seed * 0x9E37_79B9 + 5);
        let mut shape = Shape::new(&mut random);
        let names = shape.names();
        let built = TreeBuilder::new(&names, shape.describe(0)).build();
        let Err(TreeError::RingBesideOthers { ring, forgotten }) = built else {
            continue;
        };
        count += 1;
        let forgotten: usize = forgotten.parse().unwrap();
        // Nothing beats the forgotten state. The other scores, and how each task ends, are drawn
        // until the character turns round without it.
        let forgets = (0..30_000).any(|_| {
            // Often equal, since a ring through two groups can need both to be the best.
            let scores = &mut shape.scores;
            scores.fill_with(|| random.pick(&[0.2, 0.4, 0.6, 0.8]));
            shape.scores[forgotten] = 1.0;
            let root = shape.describe(0).on_event("go", &ring[0]);
            let builder = TreeBuilder::new(&names, root).allow_rings();
            let tree = builder.build().unwrap();
            let mut character = Character::new(&names);
            for state in 0..shape.parents.len() {
                let answer = random.pick(&[Status::Running, Status::Done, Status::Failed]);
                character.result(&state.to_string(), answer);
            }
            character.step(&tree);
            character.step_with(&tree, &["go"]);
            (0..40).all(|_| {
                let changed = !character.step(&tree).is_empty();
                changed && !active(&tree, &character).contains(&forgotten)
            })
        });
        assert!(forgets, "tree {seed}: {ring:?} does not forget {forgotten}");
    }
    assert!(count > 300, "{count} refused");
}
