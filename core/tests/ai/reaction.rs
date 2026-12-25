//! What can interrupt a character: `proofs/reaction/Reaction.tla`, as the author of a tree sees it.

use crate::common::{Character, high, names, scored_by};
use worldsim_core::TICKS_PER_SECOND;
use worldsim_core::ai::{
    Ai, Pick, SavedCondition, Score, StateDef, Status, Tree, TreeBuilder, Vocabulary,
};

const TASKS: [&str; 8] = [
    "aim", "shoot", "stagger", "calm", "police", "flee", "attack", "eat",
];

/// A leaf with a task of the same name.
fn leaf(name: &str) -> StateDef {
    StateDef::leaf(name).task(name)
}

fn best(name: &str, children: impl IntoIterator<Item = StateDef>) -> StateDef {
    let keep_bonus = Score::ZERO;
    StateDef::group(name, Pick::Best { keep_bonus }, children)
}

fn build(root: StateDef) -> (Vocabulary, Tree) {
    let names = names(&TASKS);
    let tree = TreeBuilder::new(&names, root).build().unwrap();
    (names, tree)
}

fn at(tree: &Tree, character: &Character) -> String {
    let last = character.run.path().last().unwrap();
    tree.name(*last).unwrap().to_owned()
}

/// The next steps change nothing.
fn quiet(tree: &Tree, character: &mut Character, steps: u64) {
    for step in 0..steps {
        assert_eq!(character.step(tree), "", "after {step} steps");
    }
}

/// `x` is a threat, `go` is a hit.
fn soldier() -> (Vocabulary, Tree) {
    let fight = StateDef::group(
        "fight",
        Pick::First,
        [leaf("aim").on_done("shoot"), leaf("shoot").on_done("aim")],
    );
    build(
        best("root", [leaf("calm"), fight, leaf("stagger")])
            .on_when([high("x")], "fight")
            .on_event("go", "stagger"),
    )
}

#[test]
fn a_soldier_under_threat_staggers_to_the_end_then_shoots() {
    let (names, tree) = soldier();
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    let (mut shots, mut since) = (0, 0);
    let mut before = String::new();
    for tick in 0..400 {
        let hit: &[&str] = if tick % 13 == 5 { &["go"] } else { &[] };
        // Each task lasts three ticks.
        let ends = if since == 2 {
            Status::Done
        } else {
            Status::Running
        };
        for task in TASKS {
            c.result(task, ends);
        }
        c.step_with(&tree, hit);
        let now = at(&tree, &c);
        if now == before {
            since += 1;
        } else {
            assert!(before != "stagger" || since >= 2, "cut at tick {tick}");
            shots += u32::from(now == "shoot");
            since = 0;
        }
        before = now;
    }
    assert!(shots > 20, "{shots} shots");
}

#[test]
fn a_reaction_is_only_cut_by_something_new() {
    let (names, tree) = build(
        best(
            "root",
            [leaf("calm"), leaf("flee"), leaf("eat"), leaf("stagger")],
        )
        .on_when([high("x")], "flee")
        .on_when([high("y")], "eat")
        .on_event("go", "stagger"),
    );
    let mut c = Character::new(&names);
    c.set("y", 1.0);
    c.step(&tree);
    assert_eq!(c.step_with(&tree, &["go"]), "-eat +stagger");
    assert_eq!(c.step(&tree), "", "hunger was there already");
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "-stagger +flee", "the threat is new");
    c.set("x", 0.0);
    quiet(&tree, &mut c, Tree::LINGER);
    assert_eq!(c.step(&tree), "-flee +eat", "nothing else was waited for");
}

#[test]
fn a_condition_that_another_one_hides_waits_for_the_reaction_too() {
    let (names, tree) = build(
        best(
            "root",
            [leaf("calm"), leaf("flee"), leaf("eat"), leaf("stagger")],
        )
        .on_when([high("x")], "flee")
        .on_when([high("y")], "eat")
        .on_event("go", "stagger"),
    );
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.step(&tree);
    c.step_with(&tree, &["go"]);
    c.set("y", 1.0);
    assert_eq!(c.step(&tree), "");
    c.set("x", 0.0);
    assert_eq!(c.step(&tree), "");
    c.result("stagger", Status::Done);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-stagger +eat");
}

#[test]
fn the_conditions_inside_a_group_do_not_cut_the_reaction_that_leads_there() {
    let fight = best("fight", [leaf("aim"), leaf("stagger")]).on_when([high("x")], "aim");
    let root = best("root", [leaf("calm"), fight.utility(scored_by("y"))]);
    let (names, tree) = build(root.on_event("go", "stagger"));
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.set("y", 0.5);
    c.step(&tree);
    assert_eq!(c.step_with(&tree, &["go"]), "-calm +stagger");
    assert_eq!(c.step(&tree), "");
}

/// `x` is a threat.
fn citizen() -> (Vocabulary, Tree) {
    let police = leaf("police").on_done("flee");
    build(best("root", [leaf("calm"), police, leaf("flee")]).on_when([high("x")], "police"))
}

#[test]
fn a_citizen_calls_the_police_once_then_flees() {
    let (names, tree) = citizen();
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    assert_eq!(c.step(&tree), "+police");
    assert_eq!(c.step(&tree), "-police +flee");
    assert_eq!(c.step(&tree), "");
    c.result("flee", Status::Done);
    assert_eq!(c.step(&tree), "");
    assert_eq!(c.step(&tree), "-flee +calm", "scores decide again");
    for _ in 0..50 {
        assert_eq!(c.step(&tree), "");
    }
    // The threat stops for a moment, then for good, then comes back.
    c.set("x", 0.0);
    quiet(&tree, &mut c, Tree::LINGER - 1);
    c.set("x", 1.0);
    quiet(&tree, &mut c, 1);
    c.set("x", 0.0);
    quiet(&tree, &mut c, Tree::LINGER);
    c.set("x", 1.0);
    assert_eq!(c.step(&tree), "-calm +police");
}

#[test]
fn a_call_that_ends_as_a_hit_lands_is_not_made_again() {
    let (names, tree) = build(
        best("root", [leaf("calm"), leaf("police"), leaf("stagger")])
            .on_when([high("x")], "police")
            .on_event("go", "stagger"),
    );
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    c.result("stagger", Status::Done);
    c.step(&tree);
    assert_eq!(c.step_with(&tree, &["go"]), "-police +stagger");
    assert_eq!(c.step(&tree), "-stagger +calm");
}

#[test]
fn a_sequence_inside_the_state_of_a_condition_can_leave_it() {
    let alarm = StateDef::group("alarm", Pick::First, [leaf("police").on_done("flee")]);
    let root = best("root", [leaf("calm"), alarm, leaf("flee")]);
    let (names, tree) = build(root.on_when([high("x")], "alarm"));
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    c.result("flee", Status::Done);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-police +flee");
    assert_eq!(c.step(&tree), "-flee +calm");
}

#[test]
fn the_next_condition_comes_before_scores() {
    let root = best("root", [leaf("calm"), leaf("police"), leaf("eat")]);
    let (names, tree) = build(
        root.on_when([high("x")], "police")
            .on_when([high("y")], "eat"),
    );
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.set("y", 1.0);
    c.result("police", Status::Done);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-police +eat");
}

/// Attacks first, but cannot reach anyone. `x` is how much it wants to eat.
fn beast(attack: StateDef) -> (Vocabulary, Tree) {
    build(best("root", [attack, leaf("eat").utility(scored_by("x"))]))
}

#[test]
fn a_state_that_failed_gives_the_next_best_one_a_chance() {
    let (names, tree) = beast(leaf("attack"));
    let mut c = Character::new(&names);
    c.set("x", 0.5);
    c.result("attack", Status::Failed);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-attack +eat");
    for _ in 1..TICKS_PER_SECOND {
        assert_eq!(c.step(&tree), "");
    }
    assert_eq!(c.step(&tree), "-eat +attack", "a second later");
}

#[test]
fn the_author_says_how_long_a_failed_state_is_left_aside() {
    let (names, tree) = beast(leaf("attack").retry_after(3));
    let mut c = Character::new(&names);
    c.set("x", 0.5);
    c.result("attack", Status::Failed);
    let log: Vec<_> = (0..6).map(|_| c.step(&tree)).collect();
    let again = "-eat +attack";
    assert_eq!(
        log,
        ["+attack", "-attack +eat", "", "", again, "-attack +eat"]
    );
}

#[test]
fn a_failed_state_is_tried_again_if_nothing_else_is_open() {
    let (names, tree) = beast(leaf("attack"));
    let mut c = Character::new(&names);
    c.result("attack", Status::Failed);
    c.step(&tree);
    c.result("attack", Status::Running);
    assert_eq!(c.step(&tree), "-attack +attack");
    // Now that it runs, it is the best again.
    c.set("x", 0.5);
    assert_eq!(c.step(&tree), "");
}

#[test]
fn a_group_whose_only_choice_failed_is_left_aside_with_it() {
    let hunt = StateDef::group("hunt", Pick::First, [leaf("attack")]);
    let (names, tree) = beast(hunt);
    let mut c = Character::new(&names);
    c.set("x", 0.5);
    c.result("attack", Status::Failed);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-attack +eat");
    assert_eq!(c.step(&tree), "");
}

#[test]
fn a_group_goes_on_after_a_failure_that_a_transition_handles() {
    let hunt = StateDef::group(
        "hunt",
        Pick::First,
        [leaf("attack").on_failed("aim"), leaf("aim")],
    );
    let (names, tree) = beast(hunt);
    let mut c = Character::new(&names);
    c.set("x", 0.5);
    c.result("attack", Status::Failed);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-attack +aim");
    assert_eq!(c.step(&tree), "");
}

#[test]
fn a_move_changes_nothing_to_what_waits_or_failed() {
    let scenarios: [(_, &[&str]); 3] = [
        (soldier(), &["aim", "stagger"]),
        (citizen(), &["police"]),
        (beast(leaf("attack")), &["attack"]),
    ];
    for ((names, tree), ends) in scenarios {
        let life = |moves: bool| {
            let mut c = Character::new(&names);
            c.set("x", 0.6);
            let mut path = Vec::new();
            for tick in 0..60 {
                for task in ends {
                    let ended = tick % 7 == 3;
                    let status = if *task == "attack" {
                        Status::Failed
                    } else {
                        Status::Done
                    };
                    c.result(task, if ended { status } else { Status::Running });
                }
                c.step_with(&tree, if tick % 11 == 4 { &["go"] } else { &[] });
                path.push(at(&tree, &c));
                if moves {
                    c.run = tree.restore(&tree.save(&c.run)).unwrap();
                }
            }
            path
        };
        assert_eq!(life(true), life(false));
    }
}

#[test]
fn a_record_that_names_unknown_conditions_or_failures_is_still_loaded() {
    let (names, tree) = citizen();
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.step(&tree);
    let mut saved = tree.save(&c.run);
    assert_eq!(saved.conditions.len(), 1);
    saved.aside = vec![("gone".to_owned(), c.run.since())];
    saved.conditions.push(SavedCondition {
        nth: 7,
        ..saved.conditions[0].clone()
    });
    c.run = tree.restore(&saved).unwrap();
    assert_eq!(c.step(&tree), "~police");

    // Nothing would tell this server when that errand is over.
    saved.errands[0].why = Some(1);
    assert!(tree.restore(&saved).is_err());
}

#[test]
fn a_citizen_hit_on_the_run_calls_and_flees_again() {
    let police = leaf("police").on_done("flee");
    let (names, tree) = build(
        best(
            "root",
            [leaf("calm"), police, leaf("flee"), leaf("stagger")],
        )
        .on_when([high("x")], "police")
        .on_event("go", "stagger"),
    );
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    c.result("stagger", Status::Done);
    c.step(&tree);
    assert_eq!(c.step(&tree), "-police +flee");
    assert_eq!(c.step_with(&tree, &["go"]), "-flee +stagger");
    assert_eq!(c.step(&tree), "-stagger +police");
    assert_eq!(c.step(&tree), "-police +flee");
}

#[test]
fn a_condition_on_a_group_has_its_turn_once_even_if_the_group_is_left() {
    let police = leaf("police").on_done("flee");
    let street = best("street", [leaf("calm"), police]).on_when([high("x")], "police");
    let (names, tree) = build(best("root", [street, leaf("flee")]));
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    c.result("flee", Status::Done);
    let log: Vec<_> = (0..4).map(|_| c.step(&tree)).collect();
    assert_eq!(
        log,
        ["+calm", "-calm +police", "-police +flee", "-flee +calm"]
    );
    quiet(&tree, &mut c, 100);
}

#[test]
fn a_guard_who_misses_attacks_again() {
    let root = best("root", [leaf("calm"), leaf("attack")]).on_when([high("x")], "attack");
    let (names, tree) = build(root);
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("attack", Status::Failed);
    c.step(&tree);
    for _ in 0..3 {
        assert_eq!(c.step(&tree), "-attack +calm");
        quiet(&tree, &mut c, TICKS_PER_SECOND - 1);
        assert_eq!(c.step(&tree), "-calm +attack");
    }
}

#[test]
fn a_flight_that_fails_does_not_make_the_character_call_at_every_tick() {
    let (names, tree) = citizen();
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    c.result("flee", Status::Failed);
    let log: Vec<_> = (0..3).map(|_| c.step(&tree)).collect();
    assert_eq!(log, ["+police", "-police +flee", "-flee +calm"]);
    quiet(&tree, &mut c, TICKS_PER_SECOND - 1);
    assert_eq!(c.step(&tree), "-calm +police");
}

/// Whatever the kind of group, and even if the task there never ends.
#[test]
fn a_thief_who_hides_comes_out_once_the_guard_is_gone() {
    for pick in [
        Pick::First,
        Pick::Best {
            keep_bonus: Score::ZERO,
        },
    ] {
        for name in ["flee", "hideout"] {
            let hideout = StateDef::group("hideout", Pick::First, [leaf("flee")]);
            let root = StateDef::group("root", pick, [leaf("calm"), hideout]);
            let (names, tree) = build(root.on_when([high("x")], name));
            let mut c = Character::new(&names);
            c.set("x", 1.0);
            assert_eq!(c.step(&tree), "+flee");
            quiet(&tree, &mut c, 100);
            c.set("x", 0.0);
            quiet(&tree, &mut c, Tree::LINGER);
            assert_eq!(c.step(&tree), "-flee +calm", "{pick:?}, {name}");
        }
    }
}

/// The second reason takes over from the first one without any move. The way in is still forgotten
/// only once both are gone.
#[test]
fn a_thief_with_two_reasons_to_hide_comes_out_once_both_are_gone() {
    let (names, tree) = build(
        StateDef::group("root", Pick::First, [leaf("calm"), leaf("flee")])
            .on_when([high("x")], "flee")
            .on_when([high("y")], "flee"),
    );
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.set("y", 1.0);
    assert_eq!(c.step(&tree), "+flee");
    c.set("x", 0.0);
    quiet(&tree, &mut c, 100);
    c.set("y", 0.0);
    quiet(&tree, &mut c, Tree::LINGER);
    assert_eq!(c.step(&tree), "-flee +calm");
}

#[test]
fn a_fact_that_goes_back_and_forth_around_its_limit_changes_nothing() {
    let (names, tree) = soldier();
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.step(&tree);
    assert_eq!(c.step_with(&tree, &["go"]), "-aim +stagger");
    for tick in 0..100 {
        c.set("x", if tick % 2 == 0 { 0.4 } else { 0.6 });
        assert_eq!(c.step(&tree), "", "tick {tick}");
    }
}

/// Attacks at most once a second, wherever the attack is written.
#[test]
fn an_attack_that_fails_at_once_never_starts_at_every_tick() {
    let fight = |task: bool| {
        let fight = StateDef::group("fight", Pick::First, [leaf("attack"), leaf("shoot")]);
        if task { fight.task("aim") } else { fight }
    };
    let trees = [
        best("root", [leaf("calm"), fight(false)]).on_when([high("x")], "fight"),
        best("root", [leaf("calm"), fight(true)]).on_when([high("x")], "fight"),
        best("root", [leaf("calm"), fight(true)]).on_event("go", "fight"),
        StateDef::group(
            "root",
            Pick::First,
            [leaf("attack").when(high("x")), leaf("calm")],
        ),
    ];
    for (index, root) in trees.into_iter().enumerate() {
        let (names, tree) = build(root);
        let mut c = Character::new(&names);
        c.set("x", 1.0);
        c.result("attack", Status::Failed);
        c.result("shoot", Status::Failed);
        let mut attacks = 0;
        for tick in 0..100 {
            let log = c.step_with(&tree, if tick == 0 { &["go"] } else { &[] });
            attacks += log.matches("+attack").count();
        }
        assert!(
            (1..=5).contains(&attacks),
            "tree {index}: {attacks} attacks"
        );
    }
}

#[test]
fn a_new_version_of_the_tree_knows_which_condition_had_its_turn() {
    let states = || [leaf("calm"), leaf("police"), leaf("flee")];
    let (names, old) = build(best("root", states()).on_when([high("x")], "police"));
    let new = best("root", states())
        .on_event("go", "calm")
        .on_when([high("y")], "flee")
        .on_when([high("z")], "police")
        .on_when([high("x")], "police");
    let new = TreeBuilder::new(&names, new).build().unwrap();
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    c.step(&old);
    assert_eq!(c.step(&old), "-police +calm");
    c.run = new.restore(&old.save(&c.run)).unwrap();
    c.set("y", 1.0);
    assert_eq!(c.step(&new), "~calm -calm +flee", "the fire is new");
}

#[test]
fn a_run_of_a_larger_tree_starts_over() {
    let (names, large) = beast(leaf("attack"));
    let (_, small) = build(best("root", [leaf("calm")]));
    let mut c = Character::new(&names);
    c.result("attack", Status::Failed);
    c.set("x", 0.5);
    c.step(&large);
    c.step(&large);
    // The same place in both trees, but `eat` failed, and the small one has no such state.
    c.result("attack", Status::Running);
    c.result("eat", Status::Failed);
    for _ in 0..=TICKS_PER_SECOND {
        c.step(&large);
    }
    assert_eq!(
        small.save(&c.run),
        small.save(&worldsim_core::ai::Run::default())
    );
    c.step(&small);
}

#[test]
fn a_condition_that_had_its_turn_changes_nothing_when_it_stops() {
    let states = [leaf("calm").when(high("y")), leaf("police")];
    let root = StateDef::group("root", Pick::First, states).on_when([high("x")], "police");
    let (names, tree) = build(root);
    let mut c = Character::new(&names);
    c.set("x", 1.0);
    c.result("police", Status::Done);
    assert_eq!(c.step(&tree), "+police");
    c.result("police", Status::Running);
    assert_eq!(c.step(&tree), "-police +police", "nothing else is open");
    c.set("y", 1.0);
    c.set("x", 0.0);
    quiet(&tree, &mut c, Tree::LINGER + 5);
}
