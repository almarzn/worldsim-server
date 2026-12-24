//! Trees that are valid, but where a character would stop choosing. They are refused.

use std::collections::BTreeMap;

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

/// A state that a transition chose is not compared with the ones beside it. If its end leads to
/// another one, and so on back to the first, the states beside the ring are never compared.
pub(super) fn no_ring_beside_others(tree: &Tree) -> Result<(), TreeError> {
    for (group, state) in tree.all() {
        let Kind::Group { pick, children } = &state.kind else {
            continue;
        };
        for &beside in children {
            let around = Around {
                tree,
                depth: tree.way(group).len(),
                group,
                compares: matches!(pick, Pick::Best { .. }),
                beside,
            };
            if let Some(ring) = around.ring() {
                let name = |state: StateId| tree.get(state).name.clone();
                return Err(TreeError::RingBesideOthers {
                    ring: ring.into_iter().map(name).collect(),
                    forgotten: name(beside),
                });
            }
        }
    }
    Ok(())
}

/// How transitions alone can lead a character in and around one group, without its child `beside`.
struct Around<'a> {
    tree: &'a Tree,
    group: StateId,
    /// Where the children of the group are on the way from the root.
    depth: usize,
    /// Whether the group compares scores, or only takes the first open child.
    compares: bool,
    beside: StateId,
}

impl Around<'_> {
    /// The targets of transitions that lead to each other, each one to the next and the last one to
    /// the first.
    fn ring(&self) -> Option<Vec<StateId>> {
        let mut after = BTreeMap::new();
        for (_, state) in self.tree.all() {
            for transition in &state.transitions {
                let target = transition.to;
                let ends = matches!(transition.on, Trigger::Done | Trigger::Failed);
                if ends && self.may_hold(target) {
                    after.entry(target).or_insert_with(|| self.after(target));
                }
            }
        }
        after.iter().find_map(|(&last, next)| {
            let mut entered = next.iter().filter(|(_, enters)| *enters);
            entered.find_map(|&(first, _)| way_between(&after, first, last))
        })
    }

    /// Where the character can go once a transition led to `target`, without `beside` being
    /// compared on the way. Also says whether this enters a child of the group anew.
    fn after(&self, target: StateId) -> Vec<(StateId, bool)> {
        let mut after = Vec::new();
        for (ends, state) in self.tree.all() {
            let way = self.tree.way(ends);
            let below = way.iter().position(|&s| s == target);
            let active = match below {
                Some(at) => can_descend(self.tree, &way[at..]),
                None => self.tree.way(target).contains(&ends),
            };
            if state.tasks.is_empty() || !active || !self.fits(&way) {
                continue;
            }
            // The child of the group that goes on, if a state inside it is the one that ends.
            let goes_on = self.child(&way).filter(|&child| child != ends);
            // Without a task, the groups around a state that ends are compared again.
            let mut around = way[..way.len() - 1].iter().skip(self.depth);
            let compared = goes_on.is_some() && around.all(|&s| self.tree.get(s).tasks.is_empty());
            if compared && self.compares {
                continue;
            }
            for status in [Status::Done, Status::Failed] {
                for next in self.leads(&way, status) {
                    if self.may_hold(next) {
                        let child = self.child(&self.tree.way(next));
                        after.push((next, child.is_some() && child != goes_on));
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
    after: &BTreeMap<StateId, Vec<(StateId, bool)>>,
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
        for &(target, _) in &after[&state] {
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
