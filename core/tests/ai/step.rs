use crate::common::{Character, high, names, scored_by};
use worldsim_core::Tick;
use worldsim_core::ai::{
    Pick, Run, Score, StateDef, Status, Tree, TreeBuilder, Utility, Vocabulary,
};

/// A state with one task of the same name.
fn leaf(name: &str) -> StateDef {
    StateDef::leaf(name).task(name)
}

fn group(name: &str, pick: Pick, children: impl IntoIterator<Item = StateDef>) -> StateDef {
    StateDef::group(name, pick, children).task(name)
}

fn build(names: &Vocabulary, root: StateDef) -> Tree {
    TreeBuilder::new(names, root).build().unwrap()
}

fn best(bonus: f32) -> Pick {
    Pick::Best {
        keep_bonus: Score::new(bonus),
    }
}

fn states(tree: &Tree, run: &Run) -> Vec<String> {
    let name = |&state| tree.name(state).unwrap().to_owned();
    run.path().iter().map(name).collect()
}

fn two_scored(bonus: f32) -> (Tree, Character) {
    let names = names(&["root", "a", "b"]);
    let tree = build(
        &names,
        group(
            "root",
            best(bonus),
            [
                leaf("a").utility(scored_by("x")),
                leaf("b").utility(scored_by("y")),
            ],
        ),
    );
    (tree, Character::new(&names))
}

#[test]
fn scores_that_cross_within_the_bonus_do_not_flicker() {
    let (tree, mut c) = two_scored(0.2);
    c.set("x", 0.5);
    c.set("y", 0.4);
    assert_eq!(c.step(&tree), "+root +a");

    for y in [0.6, 0.4, 0.65, 0.3, 0.69] {
        c.set("y", y);
        assert_eq!(c.step(&tree), "", "y = {y}");
    }

    c.set("y", 0.75);
    assert_eq!(c.step(&tree), "-a +b");
    for x in [0.9, 0.6, 0.94] {
        c.set("x", x);
        assert_eq!(c.step(&tree), "", "x = {x}");
    }
}

#[test]
fn a_veto_ends_the_active_state_whatever_its_bonus() {
    let (tree, mut c) = two_scored(1.0);
    c.set("x", 1.0);
    c.set("y", 0.1);
    assert_eq!(c.step(&tree), "+root +a");
    c.set("x", 0.0);
    assert_eq!(c.step(&tree), "-a +b");
}

#[test]
fn a_state_whose_conditions_stop_holding_is_left() {
    let names = names(&["root", "a", "b"]);
    let tree = build(
        &names,
        group("root", Pick::First, [leaf("a").when(high("x")), leaf("b")]),
    );
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "+root +a");
    c.set("x", 0.0);
    assert_eq!(c.step(&tree), "-a +b");
    // A first-pick group does not look again while the active child stays open.
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "");
}

#[test]
fn enter_runs_downwards_exit_upwards_and_shared_states_are_left_alone() {
    let names = names(&["root", "g", "a1", "a2", "b", "h", "c"]);
    let a = StateDef::leaf("a")
        .task("a1")
        .task("a2")
        .on_event("go", "b")
        .on_event("jump", "c");
    let tree = build(
        &names,
        group(
            "root",
            Pick::First,
            [
                group("g", Pick::First, [a, leaf("b").on_event("go", "a")]),
                group("h", Pick::First, [leaf("c")]),
            ],
        ),
    );
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+root +g +a1 +a2");
    assert_eq!(c.step_with(&tree, &["go"]), "-a2 -a1 +b");
    assert_eq!(c.step_with(&tree, &["go"]), "-b +a1 +a2");
    assert_eq!(c.step_with(&tree, &["jump"]), "-a2 -a1 -g +h +c");
    assert_eq!(states(&tree, &c.run), ["root", "h", "c"]);
    assert_eq!(c.run.since(), Tick(3));
}

#[test]
fn done_failed_and_an_event_each_follow_their_transition() {
    let names = names(&["root", "a", "b", "c", "d"]);
    let tree = build(
        &names,
        group(
            "root",
            Pick::First,
            [
                leaf("a").on_done("b").on_failed("c").on_event("go", "d"),
                leaf("b"),
                leaf("c"),
                leaf("d"),
            ],
        ),
    );
    for (status, events, expected) in [
        (Status::Done, &[][..], "-a +b"),
        (Status::Failed, &[], "-a +c"),
        (Status::Running, &["go"], "-a +d"),
        // An event is looked at before a result.
        (Status::Done, &["go"], "-a +d"),
    ] {
        let mut c = Character::new(&names);
        c.result("a", status);
        assert_eq!(c.step(&tree), "+root +a");
        assert_eq!(c.step_with(&tree, events), expected);
    }
}

#[test]
fn an_unhandled_result_or_event_goes_up_to_the_parent() {
    let names = names(&["root", "g", "a", "b", "c"]);
    let g = group("g", Pick::First, [leaf("a")])
        .on_done("b")
        .on_event("go", "c");
    let tree = build(
        &names,
        group("root", Pick::First, [g, leaf("b"), leaf("c")]),
    );

    let mut done = Character::new(&names);
    done.result("a", Status::Done);
    done.step(&tree);
    assert_eq!(done.step(&tree), "-a -g +b");

    let mut event = Character::new(&names);
    event.step(&tree);
    assert_eq!(event.step_with(&tree, &["go"]), "-a -g +c");
}

#[test]
fn a_result_nothing_handles_starts_the_selection_again() {
    let names = names(&["root", "a", "b"]);
    let tree = build(
        &names,
        group("root", Pick::First, [leaf("a").when(high("x")), leaf("b")]),
    );
    let mut c = Character::new(&names);
    c.result("b", Status::Failed);
    assert_eq!(c.step(&tree), "+root +b");
    // Chosen again, so it is left and entered again.
    assert_eq!(c.step(&tree), "-b +b");
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "-b +a");

    let alone = build(&names, leaf("root"));
    let mut c = Character::new(&names);
    c.result("root", Status::Done);
    assert_eq!(c.step(&alone), "+root");
    assert_eq!(c.step(&alone), "-root +root");
}

#[test]
fn a_state_is_done_when_all_its_tasks_are_done_and_failed_when_one_fails() {
    let names = names(&["a1", "a2", "b", "c"]);
    let a = StateDef::leaf("a")
        .task("a1")
        .task("a2")
        .on_done("b")
        .on_failed("c");
    let tree = build(
        &names,
        StateDef::group("root", Pick::First, [a, leaf("b"), leaf("c")]),
    );

    let mut c = Character::new(&names);
    c.result("a1", Status::Done);
    assert_eq!(c.step(&tree), "+a1 +a2");
    assert_eq!(c.step(&tree), "");
    c.result("a2", Status::Done);
    assert_eq!(c.step(&tree), "");
    assert_eq!(c.step(&tree), "-a2 -a1 +b");

    let mut c = Character::new(&names);
    c.result("a2", Status::Failed);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-a2 -a1 +c");
}

#[test]
fn there_is_at_most_one_change_per_step() {
    let names = names(&["a", "b"]);
    let tree = build(
        &names,
        StateDef::group(
            "root",
            Pick::First,
            [leaf("a").on_done("b"), leaf("b").on_done("a")],
        ),
    );
    let mut c = Character::new(&names);
    c.result("a", Status::Done);
    c.result("b", Status::Done);
    assert_eq!(c.step(&tree), "+a");
    assert_eq!(c.step(&tree), "-a +b");
    assert_eq!(c.step(&tree), "-b +a");
}

#[test]
fn a_group_with_nothing_open_inside_is_closed() {
    let names = names(&["root", "g", "a", "b"]);
    let g = group("g", Pick::First, [leaf("a").when(high("x"))]).on_done("b");
    let tree = build(&names, group("root", Pick::First, [g, leaf("b")]));
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "+root +g +a");
    // The last state inside closes just as the group finishes. The character moves on.
    c.set("x", 0.0);
    c.result("g", Status::Done);
    assert_eq!(c.step(&tree), "-a -g +b");
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+root +b");
}

#[test]
fn a_character_with_nothing_open_waits_for_the_first_state_that_opens() {
    let names = names(&["root", "a"]);
    let tree = build(
        &names,
        group("root", Pick::First, [leaf("a").when(high("x"))]),
    );
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+root");
    assert_eq!(c.step(&tree), "");
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "+a");
    c.set("x", 0.0);
    assert_eq!(c.step(&tree), "-a");
}

#[test]
fn a_transition_never_leads_into_a_group_with_nothing_open_inside() {
    let names = names(&["stroll", "shoot"]);
    let fight = StateDef::group("fight", Pick::First, [leaf("shoot").when(high("y"))]);
    let root = StateDef::group(
        "root",
        best(0.0),
        [
            leaf("stroll").utility(scored_by("x")),
            fight.utility(scored_by("z")),
        ],
    )
    .on_when([high("z")], "fight");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    c.set("x", 0.6);
    c.set("z", 0.9);
    assert_eq!(c.step(&tree), "+stroll");
    assert_eq!(c.step(&tree), "");
    c.set("y", 1.0);
    assert_eq!(c.step(&tree), "-stroll +shoot");
}

#[test]
fn the_first_condition_that_holds_wins_and_the_character_does_not_flicker() {
    let names = names(&["flee", "hide", "run"]);
    let flee = StateDef::group("flee", Pick::First, [leaf("run")]);
    let root = StateDef::group("root", Pick::First, [flee, leaf("hide")])
        .on_when([high("x")], "flee")
        .on_when([high("y")], "hide");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    c.set("y", 1.0);
    assert_eq!(c.step(&tree), "+hide");
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "-hide +run");
    assert_eq!(c.step(&tree), "");
    c.set("x", 0.0);
    assert_eq!(c.step(&tree), "-run +hide");
}

#[test]
fn scores_never_leave_the_state_that_a_condition_names() {
    let names = names(&["a", "b"]);
    let g = StateDef::group("g", Pick::First, [leaf("b")]).utility(scored_by("y"));
    let root = StateDef::group("root", best(0.0), [leaf("a").utility(scored_by("x")), g])
        .on_when([high("z")], "b");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    c.set("y", 0.5);
    assert_eq!(c.step(&tree), "+b");
    c.set("z", 1.0);
    c.set("x", 0.9);
    assert_eq!(c.step(&tree), "");
    c.set("z", 0.0);
    assert_eq!(c.step(&tree), "-b +a");
}

#[test]
fn a_condition_nearer_the_root_wins_unless_the_other_one_stays_inside_its_target() {
    let names = names(&["calm", "run", "hide"]);
    let tree = |target| {
        let flee = StateDef::group("flee", Pick::First, [leaf("run"), leaf("hide")])
            .on_when([high("y")], target);
        let root = StateDef::group("root", Pick::First, [leaf("calm"), flee]);
        build(&names, root.on_when([high("x")], "flee"))
    };
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.set("y", 1.0);
    let inside = tree("hide");
    assert_eq!(c.step(&inside), "+run");
    assert_eq!(c.step(&inside), "-run +hide");
    assert_eq!(c.step(&inside), "");

    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.set("y", 1.0);
    let outside = tree("calm");
    assert_eq!(c.step(&outside), "+run");
    assert_eq!(c.step(&outside), "");
}

#[test]
fn an_event_that_only_protects_does_not_hide_another_event_or_a_condition() {
    let names = names(&["a", "b", "c"]);
    let root = StateDef::group("root", Pick::First, [leaf("b"), leaf("c"), leaf("a")])
        .on_event("go", "b")
        .on_event("jump", "c")
        .on_when([high("x")], "a");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+b");
    assert_eq!(c.step_with(&tree, &["go", "jump"]), "-b +c");
    assert_eq!(c.step_with(&tree, &["go"]), "-c +b");
    c.set("x", 1.0);
    assert_eq!(c.step_with(&tree, &["go"]), "-b +a");
}

#[test]
fn the_deepest_state_that_handles_an_event_decides_alone() {
    let names = names(&["a", "b", "c"]);
    let g = StateDef::group("g", Pick::First, [leaf("a"), leaf("b")]).on_event("go", "b");
    let root = StateDef::group("root", Pick::First, [g, leaf("c")]).on_event("go", "c");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+a");
    assert_eq!(c.step_with(&tree, &["go"]), "-a +b");
    assert_eq!(c.step_with(&tree, &["go"]), "");
}

#[test]
fn a_character_answers_an_event_at_its_first_step() {
    let names = names(&["a", "b"]);
    let root = StateDef::group("root", Pick::First, [leaf("a"), leaf("b")]).on_event("go", "b");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    assert_eq!(c.step_with(&tree, &["go"]), "+b");
    assert_eq!(c.step(&tree), "");
}

#[test]
fn a_state_with_one_task_done_and_one_failed_has_failed() {
    let names = names(&["a", "b", "c", "d"]);
    let both = StateDef::leaf("a").task("a").task("b");
    let both = both.on_done("c").on_failed("d");
    let root = StateDef::group("root", Pick::First, [both, leaf("c"), leaf("d")]);
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+a +b");
    c.result("a", Status::Done);
    c.result("b", Status::Failed);
    assert_eq!(c.step(&tree), "");
    assert_eq!(c.step(&tree), "-b -a +d");
}

#[test]
fn a_when_transition_fires_once_and_skips_a_closed_target() {
    let names = names(&["root", "a", "b", "c"]);
    let root = group(
        "root",
        Pick::First,
        [leaf("a"), leaf("b").when(high("y")), leaf("c")],
    )
    .on_when([high("x")], "b")
    .on_when([high("x")], "c");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+root +a");
    c.set("x", 1.0);
    // `b` is closed, so the next transition in the order written applies.
    assert_eq!(c.step(&tree), "-a +c");
    assert_eq!(c.step(&tree), "");
    c.set("y", 1.0);
    assert_eq!(c.step(&tree), "-c +b");
}

#[test]
fn a_run_of_another_tree_starts_over() {
    let names = names(&["root", "a", "b"]);
    let deep = build(&names, group("root", Pick::First, [leaf("a")]));
    let shallow = build(&names, leaf("b"));
    let mut c = Character::new(&names);
    c.step(&deep);
    assert_eq!(c.step(&shallow), "!root !a +b");
}

#[test]
fn scores_do_not_undo_a_transition() {
    let names = names(&["root", "a", "b"]);
    let tree = build(
        &names,
        group(
            "root",
            best(0.1),
            [
                leaf("a").utility(scored_by("x")).on_done("b"),
                leaf("b").utility(scored_by("y")).on_done("a"),
            ],
        ),
    );
    let mut c = Character::new(&names);
    c.set("x", 0.9);
    c.set("y", 0.3);
    c.result("a", Status::Done);
    assert_eq!(c.step(&tree), "+root +a");
    assert_eq!(c.step(&tree), "-a +b");
    assert_eq!(c.step(&tree), "");
    assert_eq!(c.step(&tree), "");
    c.result("b", Status::Done);
    assert_eq!(c.step(&tree), "");
    assert_eq!(c.step(&tree), "-b +a");
}

#[test]
fn a_transition_into_another_group_reaches_the_state_it_names() {
    let names = names(&["root", "a", "g", "b", "c"]);
    let tree = build(
        &names,
        group(
            "root",
            best(0.1),
            [
                leaf("a").on_event("go", "c"),
                group(
                    "g",
                    best(0.1),
                    [
                        leaf("b").utility(scored_by("y")),
                        leaf("c").utility(scored_by("z")),
                    ],
                )
                .utility(scored_by("x")),
            ],
        ),
    );
    let mut c = Character::new(&names);
    c.set("x", 0.2);
    c.set("y", 0.9);
    c.set("z", 0.3);
    assert_eq!(c.step(&tree), "+root +a");
    assert_eq!(c.step_with(&tree, &["go"]), "-a +g +c");
    assert_eq!(c.step(&tree), "");
}

#[test]
fn a_state_reached_by_a_transition_yields_to_a_veto_and_to_a_better_group() {
    let names = names(&["root", "g", "a", "b", "c"]);
    let tree = build(
        &names,
        group(
            "root",
            best(0.1),
            [
                group(
                    "g",
                    best(0.1),
                    [
                        leaf("a").on_event("go", "b"),
                        leaf("b").utility(scored_by("y")),
                    ],
                )
                .utility(Utility::<&str>::new(Score::new(0.5), Vec::new())),
                leaf("c").utility(scored_by("x")),
            ],
        ),
    );
    let mut c = Character::new(&names);
    c.set("y", 0.3);
    assert_eq!(c.step(&tree), "+root +g +a");
    assert_eq!(c.step_with(&tree, &["go"]), "-a +b");
    c.set("y", 0.0);
    assert_eq!(c.step(&tree), "-b +a");

    c.set("y", 0.3);
    assert_eq!(c.step_with(&tree, &["go"]), "-a +b");
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "-b -g +c");
}

#[test]
fn scores_decide_again_once_a_finished_state_starts_over() {
    let names = names(&["root", "a", "b"]);
    let tree = build(
        &names,
        group(
            "root",
            best(0.1),
            [
                leaf("a").utility(scored_by("x")).on_event("go", "b"),
                leaf("b").utility(scored_by("y")),
            ],
        ),
    );
    let mut c = Character::new(&names);
    c.set("x", 0.6);
    c.set("y", 0.5);
    assert_eq!(c.step(&tree), "+root +a");
    c.result("b", Status::Done);
    assert_eq!(c.step_with(&tree, &["go"]), "-a +b");
    c.set("y", 0.7);
    c.result("b", Status::Running);
    assert_eq!(c.step(&tree), "-b +b");
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "-b +a");
}

/// `a`, or the group `b` with `b1` inside, chosen by the scores `x` and `y`.
fn beside_a_group(bonus: f32) -> (Tree, Character) {
    let names = names(&["root", "a", "b", "b1"]);
    let tree = build(
        &names,
        group(
            "root",
            best(bonus),
            [
                leaf("a").utility(scored_by("x")).on_event("go", "b"),
                group("b", Pick::First, [leaf("b1")]).utility(scored_by("y")),
            ],
        ),
    );
    (tree, Character::new(&names))
}

#[test]
fn a_finished_child_does_not_undo_the_transition_to_its_parent() {
    let (tree, mut c) = beside_a_group(0.0);
    c.set("x", 0.9);
    c.set("y", 0.3);
    assert_eq!(c.step(&tree), "+root +a");
    c.result("b1", Status::Done);
    assert_eq!(c.step_with(&tree, &["go"]), "-a +b +b1");
    assert_eq!(c.step(&tree), "-b1 +b1");
    c.result("b", Status::Done);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-b1 -b +a");
}

#[test]
fn a_finished_child_leaves_its_parent_the_keep_bonus() {
    let (tree, mut c) = beside_a_group(0.5);
    c.set("y", 0.5);
    c.result("b1", Status::Done);
    assert_eq!(c.step(&tree), "+root +b +b1");
    c.set("x", 0.51);
    assert_eq!(c.step(&tree), "-b1 +b1");
}

#[test]
fn a_better_state_wins_even_when_the_child_beside_it_always_finishes() {
    let (tree, mut c) = beside_a_group(0.1);
    c.set("y", 0.5);
    c.result("b1", Status::Done);
    assert_eq!(c.step(&tree), "+root +b +b1");
    assert_eq!(c.step(&tree), "-b1 +b1");
    c.set("x", 0.9);
    assert_eq!(c.step(&tree), "-b1 -b +a");
}

/// `a`, or the group `b` without a task of its own, with `b1` then `b2` inside.
fn beside_a_group_without_a_task(event_to: &str) -> (Tree, Character) {
    let names = names(&["a", "b1", "b2"]);
    let b = StateDef::group("b", Pick::First, [leaf("b1").on_done("b2"), leaf("b2")]);
    let tree = build(
        &names,
        StateDef::group(
            "root",
            best(0.0),
            [
                leaf("a").utility(scored_by("x")).on_event("go", event_to),
                b.utility(scored_by("y")),
            ],
        ),
    );
    let mut c = Character::new(&names);
    c.set("x", 0.9);
    c.set("y", 0.3);
    (tree, c)
}

#[test]
fn a_group_without_a_task_is_kept_only_until_the_state_inside_it_finishes() {
    for target in ["b", "b1"] {
        let (tree, mut c) = beside_a_group_without_a_task(target);
        assert_eq!(c.step(&tree), "+a");
        assert_eq!(c.step_with(&tree, &["go"]), "-a +b1", "{target}");
        assert_eq!(c.step(&tree), "", "{target}");
        c.result("b1", Status::Done);
        assert_eq!(c.step(&tree), "", "{target}");
        assert_eq!(c.step(&tree), "-b1 +a", "{target}");
    }
}

#[test]
fn an_event_that_names_the_active_state_protects_it_without_a_restart() {
    let names = names(&["a", "b"]);
    let tree = build(
        &names,
        StateDef::group(
            "root",
            best(0.0),
            [
                leaf("a").utility(scored_by("x")),
                leaf("b").utility(scored_by("y")),
            ],
        )
        .on_event("go", "b"),
    );
    let mut c = Character::new(&names);
    c.set("x", 0.3);
    c.set("y", 0.5);
    assert_eq!(c.step(&tree), "+b");
    c.set("x", 0.9);
    assert_eq!(c.step_with(&tree, &["go"]), "");
    assert_eq!(c.step(&tree), "");
    // An event that keeps coming does not hide a result.
    c.result("b", Status::Done);
    assert_eq!(c.step_with(&tree, &["go"]), "");
    assert_eq!(c.step_with(&tree, &["go"]), "-b +a");
}

#[test]
fn an_event_that_names_the_active_group_leaves_what_is_inside() {
    let names = names(&["a", "b1"]);
    let g = StateDef::group(
        "g",
        Pick::First,
        [leaf("a").on_event("jump", "b1"), leaf("b1")],
    );
    let tree = build(
        &names,
        StateDef::group("root", Pick::First, [g]).on_event("go", "g"),
    );
    let mut c = Character::new(&names);
    assert_eq!(c.step(&tree), "+a");
    assert_eq!(c.step_with(&tree, &["jump"]), "-a +b1");
    assert_eq!(c.step_with(&tree, &["go"]), "");
}

#[test]
fn a_finished_group_is_left_even_when_the_state_inside_it_finishes_too() {
    let names = names(&["g", "a", "b", "c"]);
    let g = group(
        "g",
        Pick::First,
        [leaf("a").on_done("b"), leaf("b").on_done("a")],
    )
    .on_done("c");
    let tree = build(&names, StateDef::group("root", Pick::First, [g, leaf("c")]));
    let mut c = Character::new(&names);
    c.result("a", Status::Done);
    c.result("b", Status::Done);
    assert_eq!(c.step(&tree), "+g +a");
    assert_eq!(c.step(&tree), "-a +b");
    c.result("g", Status::Done);
    assert_eq!(c.step(&tree), "-b +a");
    assert_eq!(c.step(&tree), "-a -g +c");
}

#[test]
fn a_better_state_wins_over_states_that_lead_to_each_other_inside_a_group() {
    let names = names(&["a", "g", "b", "c"]);
    let g = group(
        "g",
        Pick::First,
        [leaf("b").on_done("c"), leaf("c").on_done("b")],
    );
    let tree = build(
        &names,
        StateDef::group(
            "root",
            best(0.0),
            [leaf("a").utility(scored_by("x")), g.utility(scored_by("y"))],
        ),
    );
    let mut c = Character::new(&names);
    c.set("y", 0.5);
    c.result("b", Status::Done);
    c.result("c", Status::Done);
    assert_eq!(c.step(&tree), "+g +b");
    assert_eq!(c.step(&tree), "-b +c");
    c.set("x", 0.9);
    assert_eq!(c.step(&tree), "-c -g +a");
}

#[test]
fn a_transition_inside_a_group_keeps_the_transition_to_that_group() {
    let names = names(&["a", "b", "b1", "b2"]);
    let b = group(
        "b",
        Pick::First,
        [leaf("b1").on_event("jump", "b2"), leaf("b2")],
    );
    let tree = build(
        &names,
        StateDef::group(
            "root",
            best(0.0),
            [
                leaf("a").utility(scored_by("x")).on_event("go", "b"),
                b.utility(scored_by("y")),
            ],
        ),
    );
    let mut c = Character::new(&names);
    c.set("x", 0.9);
    c.set("y", 0.3);
    c.step(&tree);
    assert_eq!(c.step_with(&tree, &["go"]), "-a +b +b1");
    assert_eq!(c.step_with(&tree, &["jump"]), "-b1 +b2");
    assert_eq!(c.step(&tree), "");
}

#[test]
fn a_condition_keeps_its_target_when_the_task_there_finishes() {
    let names = names(&["fight", "flee", "calm"]);
    let root = StateDef::group(
        "root",
        best(0.0),
        [
            leaf("fight").utility(scored_by("x")),
            leaf("flee").utility(scored_by("y")).on_done("calm"),
            leaf("calm").utility(scored_by("y")),
        ],
    )
    .on_when([high("z")], "flee");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    c.set("x", 0.9);
    c.set("y", 0.3);
    assert_eq!(c.step(&tree), "+fight");
    c.set("z", 1.0);
    assert_eq!(c.step(&tree), "-fight +flee");
    c.result("flee", Status::Done);
    assert_eq!(c.step(&tree), "");
    // The threat is still there, so the character flees again.
    assert_eq!(c.step(&tree), "-flee +flee");
    c.set("z", 0.0);
    assert_eq!(c.step(&tree), "-flee +calm");
}

#[test]
fn a_better_state_near_the_root_comes_before_the_transition_of_a_result() {
    let names = names(&["idle", "flee", "shoot"]);
    let fight = StateDef::group("fight", Pick::First, [leaf("shoot").on_done("idle")]);
    let root = StateDef::group(
        "root",
        best(0.0),
        [
            leaf("idle").utility(scored_by("x")),
            leaf("flee").utility(scored_by("y")),
            fight.utility(scored_by("z")),
        ],
    );
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    c.set("x", 0.1);
    c.set("z", 0.4);
    assert_eq!(c.step(&tree), "+shoot");
    c.result("shoot", Status::Done);
    assert_eq!(c.step(&tree), "");
    c.set("y", 1.0);
    assert_eq!(c.step(&tree), "-shoot +flee");
}

#[test]
fn an_event_whose_target_has_closed_goes_up_to_the_parent() {
    let names = names(&["guard", "idle", "alarm"]);
    let guard = leaf("guard").when(high("x")).on_event("go", "guard");
    let root = StateDef::group("root", Pick::First, [guard, leaf("idle"), leaf("alarm")])
        .on_event("go", "alarm");
    let tree = build(&names, root);
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "+guard");
    c.set("x", 0.0);
    assert_eq!(c.step_with(&tree, &["go"]), "-guard +alarm");
}
