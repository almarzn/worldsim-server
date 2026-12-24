use worldsim_core::ai::{
    Condition, Consideration, Curve, FactId, Facts, Pick, Score, StateDef, Tree, TreeBuilder,
    TreeError, Utility, Vocabulary,
};

fn names() -> Vocabulary {
    let mut names = Vocabulary::default();
    names.facts.declare("x").unwrap();
    names.tasks.declare("t").unwrap();
    names.events.declare("e").unwrap();
    names
}

fn refused(root: StateDef) -> TreeError {
    TreeBuilder::new(&names(), root).build().unwrap_err()
}

fn group(name: &str, children: impl IntoIterator<Item = StateDef>) -> StateDef {
    StateDef::group(name, Pick::First, children)
}

fn weighted_by(fact: &str, from: f32, to: f32) -> Utility<&str> {
    Utility::new(
        Score::ONE,
        vec![Consideration::new(fact, from, to, Curve::Linear)],
    )
}

#[test]
fn an_unknown_fact_is_named_wherever_it_is_used() {
    let expected = TreeError::UnknownFact {
        state: "a".into(),
        fact: "nope".into(),
    };
    let condition = Condition::AtLeast("nope", 1.0);
    for leaf in [
        StateDef::leaf("a").when(condition.clone()),
        StateDef::leaf("a").utility(weighted_by("nope", 0.0, 1.0)),
        StateDef::leaf("a").on_when([condition], "a"),
    ] {
        assert_eq!(refused(group("root", [leaf])), expected);
    }
}

#[test]
fn an_unknown_task_or_event_is_named() {
    assert_eq!(
        refused(StateDef::leaf("a").task("nope")),
        TreeError::UnknownTask {
            state: "a".into(),
            task: "nope".into()
        }
    );
    assert_eq!(
        refused(StateDef::leaf("a").on_event("nope", "a")),
        TreeError::UnknownEvent {
            state: "a".into(),
            event: "nope".into()
        }
    );
}

#[test]
fn an_unknown_target_state_is_named() {
    assert_eq!(
        refused(StateDef::leaf("a").on_done("nowhere")),
        TreeError::UnknownState {
            state: "a".into(),
            target: "nowhere".into()
        }
    );
}

#[test]
fn a_state_name_used_twice_is_named() {
    let root = group(
        "root",
        [group("g", [StateDef::leaf("a")]), StateDef::leaf("a")],
    );
    assert_eq!(
        refused(root),
        TreeError::DuplicateState { name: "a".into() }
    );
}

#[test]
fn a_task_that_would_start_twice_is_named() {
    let mut names = Vocabulary::default();
    names.tasks.declare("t").unwrap();
    let leaf = |name: &str| StateDef::leaf(name).task("t");
    let build = |root| TreeBuilder::new(&names, root).build().map(|_| ());
    let repeated = Err(TreeError::RepeatedTask {
        state: "a".into(),
        task: "t".into(),
    });
    assert_eq!(build(leaf("a").task("t")), repeated);
    let inside = group("g", [leaf("a")]);
    assert_eq!(build(group("root", [inside]).task("t")), repeated);
    // Two states that are never active together can share a task.
    assert_eq!(build(group("root", [leaf("a"), leaf("b")])), Ok(()));
}

#[test]
fn a_group_without_a_child_is_named() {
    let root = group("root", [group("g", [])]);
    assert_eq!(refused(root), TreeError::EmptyGroup { name: "g".into() });
}

fn chain(length: usize) -> StateDef {
    (1..length)
        .rev()
        .fold(StateDef::leaf(format!("s{length}")), |child, depth| {
            group(&format!("s{depth}"), [child])
        })
}

#[test]
fn a_tree_deeper_than_the_limit_names_the_first_state_past_it() {
    assert!(
        TreeBuilder::new(&names(), chain(Tree::MAX_DEPTH))
            .build()
            .is_ok()
    );
    assert_eq!(
        refused(chain(Tree::MAX_DEPTH + 1)),
        TreeError::TooDeep {
            name: format!("s{}", Tree::MAX_DEPTH + 1)
        }
    );
}

#[test]
fn a_root_with_a_condition_is_named() {
    let root = StateDef::leaf("root").when(Condition::AtLeast("x", 1.0));
    assert_eq!(
        refused(root),
        TreeError::ConditionOnRoot {
            name: "root".into()
        }
    );
}

#[test]
fn a_number_that_cannot_work_is_named() {
    let expected = TreeError::BadNumber {
        state: "a".into(),
        fact: "x".into(),
    };
    for leaf in [
        StateDef::leaf("a").when(Condition::AtMost("x", f32::NAN)),
        StateDef::leaf("a").utility(weighted_by("x", 2.0, 2.0)),
        StateDef::leaf("a").utility(weighted_by("x", 0.0, f32::INFINITY)),
    ] {
        assert_eq!(refused(group("root", [leaf])), expected);
    }
}

struct Number(f32);

impl Facts for Number {
    fn number(&self, _: FactId) -> f32 {
        self.0
    }
}

#[test]
fn scores_show_each_child_of_a_group() {
    let root = group(
        "root",
        [
            StateDef::leaf("open").utility(weighted_by("x", 0.0, 1.0)),
            StateDef::leaf("closed").when(Condition::AtLeast("x", 0.5)),
        ],
    );
    let tree = TreeBuilder::new(&names(), root).build().unwrap();
    let id = |name| tree.state(name).unwrap();

    assert_eq!(
        tree.scores(id("root"), &Number(0.25)),
        [(id("open"), Score::new(0.25)), (id("closed"), Score::ZERO)]
    );
    assert_eq!(
        tree.scores(id("root"), &Number(0.75)),
        [(id("open"), Score::new(0.75)), (id("closed"), Score::ONE)]
    );
    assert_eq!(tree.scores(id("open"), &Number(0.25)), []);
    assert_eq!(tree.name(id("closed")), Some("closed"));
}
