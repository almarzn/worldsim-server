//! What every `Ai` does, checked on both of them.

use crate::common::{Character, names};
use worldsim_core::Tick;
use worldsim_core::ai::{
    Ai, Pick, Place, RestoreError, Saved, Script, StateDef, Status, TreeBuilder, Vocabulary,
};

fn script(names: &Vocabulary, tasks: &[&str]) -> Script {
    Script::new(tasks.iter().map(|t| names.tasks.get(t).unwrap())).unwrap()
}

/// `Script` and a `Tree` that both play the tasks in a loop.
fn players(names: &Vocabulary, tasks: &[&str]) -> [(&'static str, Box<dyn Ai>); 2] {
    let script = script(names, tasks);
    let leaves = tasks
        .iter()
        .zip(tasks.iter().cycle().skip(1))
        .map(|(t, next)| StateDef::leaf(*t).task(*t).on_done(*next).on_failed(*next));
    let tree = TreeBuilder::new(names, StateDef::group("root", Pick::First, leaves))
        .build()
        .unwrap();
    [("script", Box::new(script)), ("tree", Box::new(tree))]
}

#[test]
fn a_finished_task_is_left_at_the_next_step_and_the_next_one_entered() {
    let names = names(&["a", "b", "c"]);
    for (kind, ai) in players(&names, &["a", "b", "c"]) {
        let ai = ai.as_ref();
        let mut c = Character::new(&names);
        assert_eq!(c.step(ai), "+a", "{kind}");
        assert_eq!(c.step(ai), "", "{kind}");
        c.result("a", Status::Done);
        assert_eq!(c.step(ai), "", "{kind}");
        assert_eq!(c.step(ai), "-a +b", "{kind}");
        c.result("b", Status::Failed);
        assert_eq!(c.step(ai), "", "{kind}");
        assert_eq!(c.step(ai), "-b +c", "{kind}");
        assert_eq!(c.run.since().0, 5, "{kind}");
    }
}

#[test]
fn tasks_that_finish_at_once_still_change_once_per_step() {
    let names = names(&["a", "b"]);
    for (kind, ai) in players(&names, &["a", "b"]) {
        let ai = ai.as_ref();
        let mut c = Character::new(&names);
        c.result("a", Status::Done);
        c.result("b", Status::Done);
        for expected in ["+a", "-a +b", "-b +a"] {
            assert_eq!(c.step(ai), expected, "{kind}");
        }
    }
}

#[test]
fn a_single_finished_task_starts_over() {
    let names = names(&["a"]);
    for (kind, ai) in players(&names, &["a"]) {
        let ai = ai.as_ref();
        let mut c = Character::new(&names);
        c.result("a", Status::Done);
        assert_eq!(c.step(ai), "+a", "{kind}");
        assert_eq!(c.step(ai), "-a +a", "{kind}");
    }
}

#[test]
fn a_script_needs_a_task() {
    assert!(Script::new([]).is_none());
}

/// A new character that has lived through `steps`, each a result to set before one step.
fn after(names: &Vocabulary, ai: &dyn Ai, steps: &[Option<(&str, Status)>]) -> Character {
    let mut c = Character::new(names);
    for &step in steps {
        if let Some((task, status)) = step {
            c.result(task, status);
        }
        c.step(ai);
    }
    c
}

/// What happens from here on: `a` and `b` finish, then `c` fails.
fn rest_of_the_story(c: &mut Character, ai: &dyn Ai) -> Vec<(String, u64)> {
    let results = [
        None,
        Some(("a", Status::Done)),
        None,
        Some(("b", Status::Done)),
        None,
        Some(("c", Status::Failed)),
        None,
        None,
    ];
    results
        .into_iter()
        .map(|result| {
            if let Some((task, status)) = result {
                c.result(task, status);
            }
            (c.step(ai), c.run.since().0)
        })
        .collect()
}

#[test]
fn a_restored_run_goes_on_like_the_original() {
    let names = names(&["a", "b", "c"]);
    let done = Some(("a", Status::Done));
    for (kind, ai) in players(&names, &["a", "b", "c"]) {
        let ai = ai.as_ref();
        // Not started, running, just finished, and just after a change.
        for (steps, entered_again) in [
            (&[][..], ""),
            (&[None, None], "+a"),
            (&[None, done], "+a"),
            (&[None, done, None], "+b"),
        ] {
            let mut original = after(&names, ai, steps);
            let mut restored = after(&names, ai, steps);
            restored.run = ai.restore(&ai.save(&original.run)).unwrap();
            assert_eq!(restored.run.since(), original.run.since(), "{kind}");

            let expected = rest_of_the_story(&mut original, ai);
            let mut found = rest_of_the_story(&mut restored, ai);
            if !entered_again.is_empty() {
                let first = found[0].0.strip_prefix(entered_again);
                let first = first.map(|rest| rest.trim_start().to_owned());
                assert!(first.is_some(), "{kind} {steps:?}: {found:?}");
                found[0].0 = first.unwrap_or_default();
            }
            assert_eq!(found, expected, "{kind} {steps:?}");
        }
    }
}

#[test]
fn a_result_not_yet_acted_on_is_not_lost() {
    let names = names(&["a", "b"]);
    for (kind, ai) in players(&names, &["a", "b"]) {
        let ai = ai.as_ref();
        let original = after(&names, ai, &[Some(("a", Status::Done))]);
        // Here `a` still runs: only the saved result can move this character on.
        let mut restored = Character::new(&names);
        restored.run = ai.restore(&ai.save(&original.run)).unwrap();
        assert_eq!(restored.step(ai), "+a -a +b", "{kind}");
    }
}

#[test]
fn a_record_that_does_not_fit_is_refused() {
    let names = names(&["a", "b"]);
    let [(_, script), (_, tree)] = players(&names, &["a", "b"]);
    let script_record = script.save(&after(&names, script.as_ref(), &[None]).run);
    let tree_record = tree.save(&after(&names, tree.as_ref(), &[None]).run);
    for (kind, ai, good, foreign) in [
        ("script", &script, &script_record, &tree_record),
        ("tree", &tree, &tree_record, &script_record),
    ] {
        assert!(ai.restore(good).is_ok(), "{kind}");
        let finished = |finished: &[(usize, Status)]| Saved {
            finished: finished.to_vec(),
            ..good.clone()
        };
        for bad in [
            foreign.clone(),
            finished(&[(2, Status::Done)]),
            finished(&[(0, Status::Running)]),
            Saved {
                held: vec![2],
                ..good.clone()
            },
        ] {
            let place = bad.place.clone();
            assert_eq!(
                ai.restore(&bad).map(|_| ()),
                Err(RestoreError { place }),
                "{kind}: {bad:?}"
            );
        }
    }
}

#[test]
fn a_script_refuses_what_it_can_never_save() {
    let names = names(&["a", "b"]);
    let script = script(&names, &["a", "b"]);
    let saved = |position, since, finished: &[(usize, Status)], held: &[usize]| Saved {
        place: Place::Position(position),
        since: Tick(since),
        finished: finished.to_vec(),
        held: held.to_vec(),
    };
    assert!(script.restore(&saved(None, 0, &[], &[])).is_ok());
    assert!(
        script
            .restore(&saved(Some(1), 7, &[(0, Status::Failed)], &[]))
            .is_ok()
    );
    for bad in [
        saved(Some(2), 0, &[], &[]),
        saved(Some(u16::MAX), 0, &[], &[]),
        saved(Some(0), 0, &[(1, Status::Done)], &[]),
        saved(Some(0), 0, &[(0, Status::Done), (0, Status::Done)], &[]),
        saved(Some(0), 0, &[], &[0]),
        saved(None, 0, &[(0, Status::Done)], &[]),
        saved(None, 7, &[], &[]),
    ] {
        assert!(script.restore(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_script_resumes_at_the_position_not_at_the_first_such_task() {
    let names = names(&["a", "b", "c"]);
    let script = script(&names, &["a", "b", "a", "c"]);
    let done = Some(("a", Status::Done));
    let done_b = Some(("b", Status::Done));
    // On the second `a`, which has just finished.
    let original = after(&names, &script, &[done, done_b, None]);
    let saved = script.save(&original.run);
    assert_eq!(saved.place, Place::Position(Some(2)));

    let mut restored = Character::new(&names);
    restored.run = script.restore(&saved).unwrap();
    assert_eq!(restored.step(&script), "+a -a +c");
}

#[test]
fn a_run_of_another_ai_is_saved_as_a_new_one() {
    let names = names(&["a", "b"]);
    let [(_, _), (_, tree)] = players(&names, &["a", "b"]);
    let other = after(&names, tree.as_ref(), &[None]);
    let script = script(&names, &["a", "b"]);
    let restored = script.restore(&script.save(&other.run)).unwrap();
    assert_eq!(restored.path(), []);
}
