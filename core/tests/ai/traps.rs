//! Trees where a condition would keep a character from choosing are refused when they are built.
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

/// A condition sends the character to `a`.
fn alarmed(root: StateDef) -> StateDef {
    root.on_when([high("z")], "a")
}

/// Why the tree is refused once a condition leads to `a`.
fn caught(root: StateDef) -> Option<TreeError> {
    refused(alarmed(root))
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
        caught(best("root", beside(pair().into()))),
        Some(ring(&["a", "b"], "flee"))
    );
    let first = StateDef::group("root", Pick::First, beside(pair().into()));
    assert_eq!(caught(first), Some(ring(&["a", "b"], "flee")));
    let again = vec![leaf("a").on_done("a")];
    assert_eq!(
        caught(best("root", beside(again))),
        Some(ring(&["a"], "flee"))
    );
    let fails = vec![leaf("a").on_done("b"), leaf("b").on_failed("a")];
    assert_eq!(
        caught(best("root", beside(fails))),
        Some(ring(&["a", "b"], "flee"))
    );
}

#[test]
fn a_ring_through_groups_is_found() {
    // The end of `b` goes up to its group, which leads back to `a`.
    let g = best("g", [leaf("b"), leaf("c")]).on_done("a");
    let root = best("root", [leaf("a").on_done("b"), g, leaf("flee")]);
    assert_eq!(caught(root), Some(ring(&["a", "b"], "flee")));
    let g = best("g", [leaf("b"), leaf("c")]).on_done("a");
    let root = best("root", [leaf("a").on_done("b"), g]);
    assert_eq!(caught(root), Some(ring(&["a", "b"], "c")));

    let g = best("g", [leaf("b"), leaf("c")]).task("d").on_done("a");
    let root = best("root", [leaf("a").on_done("g"), g, leaf("flee")]);
    assert_eq!(caught(root), Some(ring(&["a", "g"], "flee")));
}

#[test]
fn a_ring_that_goes_through_a_group_is_found_with_or_without_a_task_on_it() {
    // The end of `b` leaves `g`, which leads back into `g` through `a`.
    let children = |g: StateDef| [leaf("a").on_done("b"), g, leaf("flee")];
    let g = || best("g", [leaf("b").on_done("a")]);
    let forgets_flee = Some(ring(&["a", "b"], "flee"));
    assert_eq!(caught(best("root", children(g()))), forgets_flee);
    assert_eq!(caught(best("root", children(g().task("d")))), forgets_flee);
    let first = StateDef::group("root", Pick::First, children(g()));
    assert_eq!(caught(first), forgets_flee);
}

#[test]
fn a_ring_inside_the_group_that_a_condition_leads_to_is_accepted_and_left_after_one_round() {
    let states = [leaf("a").on_done("b"), leaf("b").on_done("a"), leaf("c")];
    let states = states.map(|state| state.utility(always(0.5)));
    let calm = leaf("calm").utility(scored_by("y"));
    let combat = best("combat", states.into_iter().chain([calm]));
    let root = best("root", [leaf("flee"), combat]).on_when([high("x")], "combat");
    let tree = build(root).unwrap();
    let mut c = Character::new(&names(&["a", "b", "c", "d", "flee", "calm"]));
    c.result("a", Status::Done);
    c.result("b", Status::Done);
    c.set("x", 0.9);
    assert_eq!(c.step(&tree), "+a");
    assert_eq!(c.step(&tree), "-a +b");
    c.set("y", 0.9);
    let changes: Vec<_> = (0..3).map(|_| c.step(&tree)).collect();
    assert!(
        changes.iter().any(|change| change.ends_with("+calm")),
        "{changes:?}"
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
    let Some(TreeError::RingBesideOthers { mut ring, .. }) =
        build(alarmed(best("root", states))).err()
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
    assert_eq!(caught(root), Some(ring(&["a"], "b")));
}

#[test]
fn a_state_that_is_never_the_first_open_one_is_on_no_ring() {
    let g = |b| StateDef::group("g", Pick::First, [b, leaf("c").on_done("a")]).task("d");
    let root = |b| best("root", [leaf("a").on_done("g"), g(b), leaf("flee")]);
    assert_eq!(caught(root(StateDef::leaf("b"))), None);
    // It fails, and the next one takes its place.
    assert_eq!(caught(root(leaf("b"))), Some(ring(&["a", "g"], "flee")));
    assert_eq!(caught(root(leaf("b").on_failed("flee"))), None);
    assert_eq!(
        caught(root(StateDef::leaf("b").when(high("x")))),
        Some(ring(&["a", "g"], "flee"))
    );
    // A group closes when a fact brings every score inside it to 0.
    let scored = best("h", [StateDef::leaf("b").utility(scored_by("x"))]);
    assert_eq!(caught(root(scored)), Some(ring(&["a", "g"], "flee")));
    assert_eq!(caught(root(best("h", [StateDef::leaf("b")]))), None);
}

#[test]
fn a_ring_that_no_condition_leads_to_is_left_after_one_round() {
    let ring = [leaf("a").on_done("b"), leaf("b").on_done("a")];
    let states = ring.map(|state| state.utility(always(0.5))).into_iter();
    let flee = leaf("flee").utility(scored_by("x"));
    let root = best("root", states.chain([flee])).on_event("go", "a");
    let tree = build(root).unwrap();
    let mut c = Character::new(&names(&["a", "b", "c", "d", "flee", "calm"]));
    c.result("a", Status::Done);
    c.result("b", Status::Done);
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "+flee");
    assert_eq!(c.step_with(&tree, &["go"]), "-flee +a");
    assert_eq!(c.step(&tree), "-a +b");
    assert_eq!(c.step(&tree), "-b +flee");
}

#[test]
fn a_ring_forgets_nobody_outside_the_state_of_its_condition() {
    let patrol = |a: StateDef| best("patrol", [a, leaf("b").on_done("a")]);
    let patrol = patrol(leaf("a").on_done("b")).on_when([high("x")], "a");
    assert_eq!(refused(best("root", [patrol, leaf("flee")])), None);
}

#[test]
fn a_condition_that_leads_to_a_group_without_a_task_keeps_the_character_there() {
    let combat = best("combat", [leaf("a"), leaf("b").utility(always(0.5))]);
    let flee = leaf("flee").utility(scored_by("y"));
    let root = best("root", [combat.utility(always(0.1)), flee]).on_when([high("x")], "combat");
    let tree = build(root).unwrap();
    let mut c = Character::new(&names(&["a", "b", "c", "d", "flee", "calm"]));
    c.set("y", 0.9);
    c.set("x", 0.9);
    assert_eq!(c.step(&tree), "+a");
    c.result("a", Status::Failed);
    c.result("b", Status::Done);
    assert_eq!(c.step(&tree), "");
    assert_eq!(c.step(&tree), "-a +b");
    assert_eq!(c.step(&tree), "-b +b");
    c.set("x", 0.0);
    let changes: Vec<_> = (0..Tree::LINGER + 2).map(|_| c.step(&tree)).collect();
    assert_eq!(changes.last().unwrap(), "");
    assert!(changes.contains(&"-b +flee".to_owned()), "{changes:?}");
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
    assert_eq!(caught(all), None);
    // The states of another group are not beside the ring, but that group is.
    let own = best("g", [leaf("a").on_done("b"), leaf("b").on_done("a")]).task("d");
    let other = best("h", [leaf("c"), leaf("flee")]);
    let forgets_h = Some(ring(&["a", "b"], "h"));
    assert_eq!(caught(best("root", [own, other])), forgets_h);
    let ends = [leaf("a").on_done("b"), leaf("b"), leaf("flee")];
    assert_eq!(caught(best("root", ends)), None);
    // `calm` is only open once `a` has closed, so nothing keeps it waiting.
    let apart = [
        leaf("a").when(high("x")).on_done("b"),
        leaf("b").on_done("a"),
        leaf("calm").when(low("x")),
    ];
    assert_eq!(caught(best("root", apart)), None);
}

#[test]
fn a_ring_is_found_even_if_its_states_are_never_open_together() {
    // Shoot while there is ammunition, reload when there is none.
    let root = [
        leaf("a").when(high("x")).on_done("b"),
        leaf("b").when(low("x")).on_done("a"),
        leaf("flee"),
    ];
    assert_eq!(caught(best("root", root)), Some(ring(&["a", "b"], "flee")));
}

#[test]
fn a_ring_can_be_allowed() {
    let root = alarmed(best("root", [leaf("a").on_done("a"), leaf("flee")]));
    let names = names(&["a", "flee"]);
    assert!(TreeBuilder::new(&names, root).allow_rings().build().is_ok());
}

fn always(score: f32) -> Utility<String> {
    Utility::new(Score::new(score), Vec::new())
}

/// A random tree with at most one condition, where any task can end and lead anywhere.
struct Shape {
    parents: Vec<usize>,
    pick_first: Vec<bool>,
    tasks: Vec<bool>,
    done: Vec<Option<usize>>,
    failed: Vec<Option<usize>>,
    scores: Vec<f32>,
    /// A condition on the first state leads to the second one, inside it.
    reaction: Option<(usize, usize)>,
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
        let busy = random.chance(50);
        let leaf = |state| !parents[1..].contains(&state);
        let target = random.pick(&all[1..]);
        let reaction = random.chance(75).then(|| {
            let around = around(&parents, target);
            (random.pick(&around), target)
        });
        Self {
            reaction,
            pick_first: (0..count).map(|_| random.chance(25)).collect(),
            tasks: (0..count)
                .map(|s| leaf(s) || busy || random.chance(30))
                .collect(),
            scores: (0..count).map(|_| 0.1 + 0.8 * random.unit()).collect(),
            parents,
            done,
            failed,
        }
    }

    fn around(&self, state: usize) -> Vec<usize> {
        around(&self.parents, state)
    }

    /// Whether a condition can keep the character in a group without a task, which never ends.
    fn may_stay(&self) -> bool {
        self.reaction.is_some() && self.tasks.contains(&false)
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
        if let Some((_, target)) = self.reaction.filter(|&(on, _)| on == state) {
            def = def.on_when([high("x")], target.to_string());
        }
        def.utility(always(self.scores[state]))
    }

    fn names(&self) -> Vocabulary {
        let tasks: Vec<_> = (0..self.parents.len()).map(|s| s.to_string()).collect();
        names(&tasks.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

/// The state, and those around it.
fn around(parents: &[usize], state: usize) -> Vec<usize> {
    let up = |&state: &usize| (state != 0).then(|| parents[state]);
    std::iter::successors(Some(state), up).collect()
}

fn active(tree: &Tree, character: &Character) -> Vec<usize> {
    let path = character.run.path().iter();
    let names = path.map(|&state| tree.name(state).unwrap());
    names.map(|name| name.parse().unwrap()).collect()
}

#[test]
fn an_accepted_tree_never_forgets_the_best_state() {
    let (mut accepted, mut refused) = (0, 0);
    for seed in 0..6_000 {
        let mut random = Random(seed * 0x9E37_79B9 + 5);
        let shape = Shape::new(&mut random);
        let names = shape.names();
        let Ok(tree) = TreeBuilder::new(&names, shape.describe(0)).build() else {
            refused += 1;
            continue;
        };
        if shape.may_stay() {
            continue;
        }
        accepted += 1;
        // The best state of each group that compares scores.
        let groups = (0..shape.parents.len()).filter(|&group| {
            // The check only speaks for the groups inside the state that the condition is on.
            let on = shape.reaction.map_or(0, |(on, _)| on);
            !shape.pick_first[group] && shape.around(group).contains(&on)
        });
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
        // The condition holds all the time, or by turns.
        let turns = random.pick(&[600, 600, 40, 10]);
        for tick in 0..600 {
            character.set("x", if tick / turns % 2 == 0 { 0.9 } else { 0.1 });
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
fn a_refused_tree_can_forget_the_state_it_names_while_a_condition_holds() {
    let mut count = 0;
    for seed in 0..3_000 {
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
            let builder = TreeBuilder::new(&names, shape.describe(0)).allow_rings();
            let tree = builder.build().unwrap();
            let mut character = Character::new(&names);
            let varied = random.pick(&[0, 2, 5, 10]);
            let mut answer = |character: &mut Character| {
                for state in 0..shape.parents.len() {
                    let answer = random.pick(&[Status::Running, Status::Done, Status::Failed]);
                    character.result(&state.to_string(), answer);
                }
            };
            answer(&mut character);
            character.step(&tree);
            character.set("x", 0.9);
            // The reaction can take a few steps, and other results, to get on the ring.
            for tick in 0..40 {
                if tick < varied {
                    answer(&mut character);
                }
                character.step(&tree);
            }
            // It keeps turning, though a state that failed can be left aside for a second.
            (0..4).all(|_| {
                let mut steps = (0..30).map(|_| {
                    let changed = !character.step(&tree).is_empty();
                    (changed, active(&tree, &character).contains(&forgotten))
                });
                steps.try_fold(false, |turned, (changed, there)| {
                    (!there).then_some(turned | changed)
                }) == Some(true)
            })
        });
        assert!(forgets, "tree {seed}: {ring:?} does not forget {forgotten}");
    }
    assert!(count > 300, "{count} refused");
}
