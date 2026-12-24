//! What every `Ai` does, checked on both of them.

mod common;

use common::{Character, names};
use worldsim_core::ai::{Ai, Pick, Script, StateDef, Status, TreeBuilder, Vocabulary};

/// `Script` and a `Tree` that both play the tasks in a loop.
fn players(names: &Vocabulary, tasks: &[&str]) -> [(&'static str, Box<dyn Ai>); 2] {
    let script = Script::new(tasks.iter().map(|t| names.tasks.get(t).unwrap())).unwrap();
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
