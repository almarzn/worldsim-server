use crate::common::{Character, names, scored_by};
use worldsim_core::Keep;
use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Pick, Place, RestoreError, Saved, SavedErrand, SavedState, Score, StateDef, Status, Tree,
    TreeBuilder, Vocabulary,
};

fn setup() -> (Vocabulary, Tree) {
    let names = names(&["root", "g", "a", "b", "c"]);
    let g = StateDef::group(
        "g",
        Pick::Best {
            keep_bonus: Score::new(0.2),
        },
        [
            StateDef::leaf("a").task("a").utility(scored_by("x")),
            StateDef::leaf("b")
                .task("b")
                .utility(scored_by("y"))
                .on_done("c"),
        ],
    )
    .task("g");
    let root = StateDef::group(
        "root",
        Pick::First,
        [g, StateDef::leaf("c").task("c").on_event("go", "g")],
    )
    .task("root");
    let tree = TreeBuilder::new(&names, root).build().unwrap();
    (names, tree)
}

/// States that each have one task of the same name.
fn states(names: &[&str]) -> Place {
    let state = |name: &&str| SavedState {
        name: (*name).to_owned(),
        tasks: vec![(*name).to_owned()],
    };
    Place::States(names.iter().map(state).collect())
}

/// The same facts, events and results from here on.
fn rest_of_the_story(c: &mut Character, tree: &Tree) -> Vec<String> {
    let mut log = vec![c.step(tree), c.step(tree)];
    log.push(c.step_with(tree, &["go"]));
    c.set("y", 0.9);
    log.push(c.step(tree));
    log
}

#[test]
fn a_run_restored_elsewhere_makes_the_same_choices() {
    let (names, tree) = setup();
    let mut original = Character::new(&names);
    let mut restored = Character::new(&names);
    for c in [&mut original, &mut restored] {
        // `y` is within the bonus of `x`: only the active child explains the choice.
        c.set("x", 0.5);
        c.set("y", 0.6);
        c.result("b", Status::Done);
    }
    original.set("y", 0.4);
    original.step(&tree);
    original.set("y", 0.9);
    assert_eq!(original.step(&tree), "-a +b");

    // `b` has just finished, and the result has not been acted on.
    let saved = tree.save(&original.run);
    assert_eq!(saved.place, states(&["root", "g", "b"]));
    restored.set("y", 0.9);
    restored.run = tree
        .restore(&Saved::found(saved.keep().as_ref()).unwrap())
        .unwrap();
    assert_eq!(restored.run.since(), original.run.since());

    let original_log = rest_of_the_story(&mut original, &tree);
    let restored_log = rest_of_the_story(&mut restored, &tree);
    assert_eq!(original_log[0], "-b -g +c");
    assert_eq!(restored_log[0], "~root ~g ~b -b -g +c");
    assert_eq!(restored_log[1..], original_log[1..]);
}

#[test]
fn the_keep_bonus_holds_after_a_restore() {
    let (names, tree) = setup();
    let mut original = Character::new(&names);
    original.set("x", 0.6);
    original.set("y", 0.5);
    original.step(&tree);

    let mut restored = Character::new(&names);
    restored.set("x", 0.6);
    restored.set("y", 0.7);
    restored.run = tree.restore(&tree.save(&original.run)).unwrap();
    // A new character would take `b`, the best. This one stays on `a`.
    assert_eq!(restored.step(&tree), "~root ~g ~a");
    assert_eq!(restored.step(&tree), "");
}

#[test]
fn an_unknown_path_is_refused() {
    let (_, tree) = setup();
    let saved = |states: &[&str], finished: &[(usize, Status)]| Saved {
        place: self::states(states),
        since: Tick::default(),
        finished: finished.to_vec(),
        errands: Vec::new(),
        conditions: Vec::new(),
        aside: Vec::new(),
    };
    for bad in [
        saved(&["root", "g", "gone"], &[]),
        saved(&["g", "a"], &[]),
        saved(&["root", "a"], &[]),
        saved(&["root", "c", "a"], &[]),
        saved(&["root", "g"], &[]),
        saved(&["root", "g"], &[(1, Status::Failed)]),
        saved(&["root", "c"], &[(2, Status::Done)]),
        saved(&["root", "c"], &[(1, Status::Running)]),
        saved(&["root", "c"], &[(1, Status::Done), (0, Status::Done)]),
    ] {
        assert_eq!(
            tree.restore(&bad).map(|_| ()),
            Err(RestoreError {
                place: bad.place.clone()
            }),
            "{bad:?}"
        );
    }
    let busy = |why, owner, entered, stage| Saved {
        errands: vec![SavedErrand {
            why,
            owner,
            entered,
            stage,
            been: vec!["gone".to_owned()],
        }],
        ..saved(&["root", "c"], &[])
    };
    assert!(tree.restore(&busy(None, 0, 1, 1)).is_ok());
    assert!(tree.restore(&busy(None, 0, 2, 1)).is_ok());
    for (why, owner, entered, stage) in [
        (None, 0, 1, 2),
        (None, 1, 2, 1),
        (None, 0, 0, 1),
        (None, 0, 3, 1),
        (Some(0), 0, 1, 1),
    ] {
        let bad = busy(why, owner, entered, stage);
        assert!(tree.restore(&bad).is_err(), "{bad:?}");
    }
    assert!(tree.restore(&saved(&["root"], &[])).is_ok());
    assert!(tree.restore(&saved(&[], &[])).is_ok());
}

#[test]
fn a_state_reached_by_a_transition_stays_after_a_restore() {
    let names = names(&["a", "b"]);
    let root = StateDef::group(
        "root",
        Pick::Best {
            keep_bonus: Score::ZERO,
        },
        [
            StateDef::leaf("a")
                .task("a")
                .utility(scored_by("x"))
                .on_event("go", "b"),
            StateDef::leaf("b").task("b").utility(scored_by("y")),
        ],
    );
    let tree = TreeBuilder::new(&names, root).build().unwrap();
    let mut original = Character::new(&names);
    let mut restored = Character::new(&names);
    for c in [&mut original, &mut restored] {
        c.set("x", 0.9);
        c.set("y", 0.3);
    }
    original.step(&tree);
    assert_eq!(original.step_with(&tree, &["go"]), "-a +b");

    restored.run = tree.restore(&tree.save(&original.run)).unwrap();
    assert_eq!(restored.step(&tree), "~b");
    assert_eq!(restored.step(&tree), "");
}

#[test]
fn a_state_whose_tasks_changed_is_refused() {
    let (_, tree) = setup();
    let saved = |tasks: &[&str]| {
        let mut saved = Saved {
            place: states(&["root", "c"]),
            since: Tick::default(),
            finished: Vec::new(),
            errands: Vec::new(),
            conditions: Vec::new(),
            aside: Vec::new(),
        };
        if let Place::States(states) = &mut saved.place {
            states[1].tasks = tasks.iter().map(|t| (*t).to_owned()).collect();
        }
        saved
    };
    assert!(tree.restore(&saved(&["c"])).is_ok());
    for tasks in [&[][..], &["a"], &["c", "a"], &["a", "c"], &["c", "c"]] {
        assert!(tree.restore(&saved(tasks)).is_err(), "{tasks:?}");
    }
}
