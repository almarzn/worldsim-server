//! Trees that are valid, but where a character would stop choosing. They are refused.

use std::collections::{BTreeMap, BTreeSet};

use super::tree::{Kind, Trigger};
use super::{Condition, Pick, Score, StateId, Status, Tree, TreeError};

/// A condition only counts while the state that it is written on is active. If it leads outside,
/// it stops counting at once, and two of them can send the character back and forth. If it leads
/// inside, the condition nearest to the root settles it.
pub(super) fn conditions_lead_inside(tree: &Tree) -> Result<(), TreeError> {
    for (id, state) in tree.all() {
        for transition in &state.transitions {
            let leads = matches!(transition.on, Trigger::When(_));
            if leads && !tree.way(transition.to).contains(&id) {
                return Err(TreeError::ConditionLeadsOutside {
                    state: state.name.clone(),
                    target: tree.get(transition.to).name.clone(),
                });
            }
        }
    }
    Ok(())
}

/// A reaction to a condition goes to its end, and the states beside it wait. If its states lead to
/// each other, it only ends with the condition, however good the states beside it are.
pub(super) fn no_ring_beside_others(tree: &Tree) -> Result<(), TreeError> {
    for (group, state) in tree.all() {
        let Kind::Group { children, .. } = &state.kind else {
            continue;
        };
        let way = tree.way(group);
        for &on in &way {
            let transitions = tree.get(on).transitions.iter();
            for leads in transitions.filter(|t| matches!(t.on, Trigger::When(_))) {
                for &beside in children {
                    let around = Around {
                        tree,
                        on,
                        depth: way.len(),
                        group,
                        beside,
                    };
                    if let Some(ring) = around.ring(leads.to) {
                        let name = |state: StateId| tree.get(state).name.clone();
                        return Err(TreeError::RingBesideOthers {
                            ring: ring.into_iter().map(name).collect(),
                            forgotten: name(beside),
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

/// How a reaction can lead a character in and around one group, without its child `beside`.
struct Around<'a> {
    tree: &'a Tree,
    /// The state that the condition is written on. The reaction is over once it leaves that state.
    on: StateId,
    group: StateId,
    /// Where the children of the group are on the way from the root.
    depth: usize,
    beside: StateId,
}

impl Around<'_> {
    /// The targets of transitions that lead to each other, each one to the next and the last one to
    /// the first, once a reaction that starts at `first` can reach them.
    fn ring(&self, first: StateId) -> Option<Vec<StateId>> {
        let mut found = BTreeSet::from([first]);
        let mut reached = vec![first];
        while let Some(target) = reached.pop() {
            for (_, next) in self.after(target) {
                if found.insert(next) {
                    reached.push(next);
                }
            }
        }
        let forgets = |target: &StateId| self.may_hold(*target);
        let after = found.into_iter().filter(forgets).map(|target| {
            let next = self.after(target).into_iter();
            let next = next.filter(|(ends, next)| self.fits(ends) && self.may_hold(*next));
            (target, next.map(|(_, next)| next).collect())
        });
        let after: BTreeMap<_, Vec<_>> = after.collect();
        after.iter().find_map(|(&last, next)| {
            // Somewhere on the ring, the character is in the group.
            let mut inside = next
                .iter()
                .filter(|&&s| self.tree.way(s).contains(&self.group));
            inside.find_map(|&first| way_between(&after, first, last))
        })
    }

    /// Where a reaction that is at `target` can go next, with the way to the state that ends.
    fn after(&self, target: StateId) -> Vec<(Vec<StateId>, StateId)> {
        let mut after = Vec::new();
        for (ends, state) in self.tree.all() {
            let way = self.tree.way(ends);
            // The end of a state around the target waits for the reaction.
            let below = way.iter().position(|&s| s == target);
            let active = below.is_some_and(|at| can_descend(self.tree, &way[at..]));
            if state.tasks.is_empty() || !active || ends == self.on {
                continue;
            }
            for status in [Status::Done, Status::Failed] {
                for next in self.leads(&way, status) {
                    // What happens inside the target leaves the reaction where it is.
                    let to = self.tree.way(next);
                    let moves = ends == target || next == target || !to.contains(&target);
                    if moves && next != self.on && to.contains(&self.on) {
                        after.push((way.clone(), next));
                    }
                }
            }
        }
        after
    }

    /// Where the end of the last state of `way` can lead. The first target that nothing can close
    /// hides the others.
    fn leads(&self, way: &[StateId], status: Status) -> Vec<StateId> {
        let mut leads = Vec::new();
        for transition in way
            .iter()
            .rev()
            .flat_map(|&s| &self.tree.get(s).transitions)
        {
            if !transition.on.follows(status) {
                continue;
            }
            leads.push(transition.to);
            let target = self.tree.way(transition.to).into_iter();
            let mut entered = target.filter(|state| !way.contains(state));
            if entered.all(|state| self.tree.get(state).conditions.is_empty()) {
                break;
            }
        }
        leads
    }

    /// The child of the group on the way to a state inside it.
    fn child(&self, way: &[StateId]) -> Option<StateId> {
        let inside = way.get(self.depth - 1) == Some(&self.group);
        way.get(self.depth).copied().filter(|_| inside)
    }

    /// Whether the last state of `way` can be active while `beside` is open and forgotten.
    fn fits(&self, way: &[StateId]) -> bool {
        let beside = &self.tree.get(self.beside).conditions;
        self.child(way).is_none_or(|child| {
            child != self.beside
                && way[self.depth..]
                    .iter()
                    .all(|&s| can_hold_together(&self.tree.get(s).conditions, beside))
        })
    }

    /// Whether a transition to this state leaves `beside` forgotten. One that leads to the group,
    /// or to a group around it, lets it choose.
    fn may_hold(&self, state: StateId) -> bool {
        let chooses = self.tree.way(self.group).contains(&state);
        !chooses && self.fits(&self.tree.way(state))
    }
}

/// The shortest way from `first` to `last`, both included.
fn way_between(
    after: &BTreeMap<StateId, Vec<StateId>>,
    first: StateId,
    last: StateId,
) -> Option<Vec<StateId>> {
    let mut found = vec![(first, None)];
    let mut at = 0;
    while let Some(&(state, _)) = found.get(at) {
        if state == last {
            let before = |&at: &usize| found[at].1;
            let mut way: Vec<_> = std::iter::successors(Some(at), before)
                .map(|at| found[at].0)
                .collect();
            way.reverse();
            return Some(way);
        }
        for &target in &after[&state] {
            if found.iter().all(|&(known, _)| known != target) {
                found.push((target, Some(at)));
            }
        }
        at += 1;
    }
    None
}

/// Whether the character can choose its way down these states. A group that takes the first open
/// child never reaches those after one that can neither close nor fail.
fn can_descend(tree: &Tree, way: &[StateId]) -> bool {
    way.windows(2).all(|step| match &tree.get(step[0]).kind {
        Kind::Group {
            pick: Pick::First,
            children,
        } => {
            let before = children.iter().take_while(|&&child| child != step[1]);
            before.copied().all(|child| can_give_way(tree, child))
        }
        Kind::Group { .. } | Kind::Leaf => true,
    })
}

fn can_give_way(tree: &Tree, state: StateId) -> bool {
    let found = tree.get(state);
    let empty = match &found.kind {
        Kind::Leaf => false,
        Kind::Group { pick, children } => children.iter().all(|&child| {
            let utility = &tree.get(child).utility;
            let scores = !utility.considerations.is_empty() || utility.weight == Score::ZERO;
            matches!(pick, Pick::Best { .. }) && scores || can_give_way(tree, child)
        }),
    };
    empty || !found.conditions.is_empty() || can_fail(tree, state)
}

/// Whether the state can fail without a transition that always says what to do then.
fn can_fail(tree: &Tree, state: StateId) -> bool {
    let around = tree.way(state);
    let mut transitions = around.iter().flat_map(|&s| &tree.get(s).transitions);
    let handled = transitions.any(|transition| {
        let target = tree.way(transition.to);
        let never_closes = target.iter().all(|&s| tree.get(s).conditions.is_empty());
        transition.on.follows(Status::Failed) && never_closes
    });
    !tree.get(state).tasks.is_empty() && !handled
}

fn can_hold_together(some: &[Condition], others: &[Condition]) -> bool {
    let apart = |one: &Condition, other: &Condition| match (one, other) {
        (Condition::AtLeast(a, from), Condition::AtMost(b, to))
        | (Condition::AtMost(b, to), Condition::AtLeast(a, from)) => a == b && from > to,
        _ => false,
    };
    some.iter().all(|s| others.iter().all(|o| !apart(s, o)))
}
