//! The promises of `proofs/state-tree/StateTree.tla`, checked on the real code in every
//! situation that the tree of the model can reach.

use crate::common::{Character, names, scored_by};
use worldsim_core::Tick;
use worldsim_core::ai::{Ai, Pick, Run, Saved, Score, StateDef, Status, Tree, TreeBuilder};

/// `a`, or the group `g` with `b1` or `b2` inside. Each state has one task of the same name.
fn tree(names: &worldsim_core::ai::Vocabulary) -> Tree {
    let best = Pick::Best {
        keep_bonus: Score::ZERO,
    };
    let state = |name: &str, fact| StateDef::leaf(name).task(name).utility(scored_by(fact));
    let g = StateDef::group("g", best, [state("b1", "y"), state("b2", "z")])
        .task("g")
        .utility(scored_by("low"));
    let root = ["a", "g", "b1", "b2"].iter().fold(
        StateDef::group("root", best, [state("a", "x"), g]),
        |root, target| root.on_event(format!("to_{target}"), *target),
    );
    TreeBuilder::new(names, root).build().unwrap()
}

/// One step from `saved`: which states are the best, what happens, and what the tasks answer.
struct Step<'a> {
    saved: &'a Saved,
    top: &'a str,
    inner: &'a str,
    event: Option<&'a str>,
    done: &'a [&'a str],
}

fn path(tree: &Tree, run: &Run) -> Vec<String> {
    let name = |&state| tree.name(state).unwrap().to_owned();
    run.path().iter().map(name).collect()
}

/// Plays the step, checks the promises, and returns where the character is now.
fn check(names: &worldsim_core::ai::Vocabulary, tree: &Tree, step: &Step) -> Saved {
    let Step { saved, top, .. } = *step;
    let mut c = Character::new(names);
    c.set("low", 0.5);
    c.set("x", if top == "a" { 0.9 } else { 0.1 });
    c.set("y", if step.inner == "b1" { 0.9 } else { 0.1 });
    c.set("z", if step.inner == "b2" { 0.9 } else { 0.1 });
    for &task in step.done {
        c.result(task, Status::Done);
    }
    c.run = tree.restore(saved).unwrap();
    let before = path(tree, &c.run);
    let event = step.event.map(|target| format!("to_{target}"));
    let events: Vec<_> = event.iter().map(String::as_str).collect();
    let log = c.step_with(tree, &events);
    let after = path(tree, &c.run);

    // The first state that was left, even if it was entered again at once.
    let left = (1..before.len()).find(|&d| log.contains(&format!("-{}", before[d])));
    let finished: Vec<_> = saved.finished.iter().map(|&(depth, _)| depth).collect();
    let context = format!("{saved:?} -> {log} -> {after:?}, best {top} {}", step.inner);
    if step.event.is_none() {
        if let Some(depth) = left {
            let ended = finished.contains(&depth);
            assert!(ended || !saved.held.contains(&depth), "undone: {context}");
            assert!(
                ended || after[depth] != before[depth],
                "restarted: {context}"
            );
        }
        if let Some(&first) = finished.first() {
            assert!(left.is_some_and(|depth| depth <= first), "stuck: {context}");
        }
        if !saved.held.contains(&1) {
            assert_eq!(after[1], top, "a better state lost: {context}");
        }
    }
    Saved {
        since: Tick(0),
        ..tree.save(&c.run)
    }
}

#[test]
fn every_choice_keeps_the_promises_of_the_model() {
    let mut names = names(&["a", "g", "b1", "b2"]);
    names.facts.declare("low").unwrap();
    for target in ["a", "g", "b1", "b2"] {
        names.events.declare(format!("to_{target}")).unwrap();
    }
    let tree = tree(&names);
    let mut seen = vec![tree.save(&Run::default())];
    let mut next = 0;
    while let Some(saved) = seen.get(next).cloned() {
        next += 1;
        for top in ["a", "g"] {
            for inner in ["b1", "b2"] {
                for event in [None, Some("a"), Some("g"), Some("b1"), Some("b2")] {
                    for done in [&[][..], &["a", "b1", "b2"], &["g"], &["a", "g", "b1", "b2"]] {
                        let step = Step {
                            saved: &saved,
                            top,
                            inner,
                            event,
                            done,
                        };
                        let found = check(&names, &tree, &step);
                        if !seen.contains(&found) {
                            seen.push(found);
                        }
                    }
                }
            }
        }
    }
    // Not started, then each path with every mix of finished states and of held states: 2 x 2
    // for `a`, 4 x 4 for each state inside `g`.
    assert_eq!(seen.len(), 1 + 2 * 2 + 2 * (4 * 4));
}
