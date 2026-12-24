//! Each intention ends up with exactly one outcome.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use worldsim_world_messages::{
    CaughtUp, Ending, IntentionId, MARGIN, Name, OpenIntentions, Outcome, Timestamp,
};

const ID: IntentionId = IntentionId(1);
const DEADLINE: Timestamp = Timestamp(60_000);

fn outcome(id: IntentionId, ending: Ending) -> Outcome {
    Outcome {
        intention: id,
        about: Name::new("group-7").unwrap(),
        ending,
    }
}

fn open() -> OpenIntentions {
    let mut open = OpenIntentions::default();
    open.open(ID, DEADLINE);
    open
}

fn caught_up(asked_at: Timestamp) -> CaughtUp {
    CaughtUp { asked_at }
}

#[test]
fn the_first_outcome_counts() {
    let mut open = open();
    assert_eq!(open.hear(&outcome(ID, Ending::Done)), Some(Ending::Done));
    assert_eq!(open.hear(&outcome(ID, Ending::Failed)), None);
    assert_eq!(open.hear(&outcome(ID, Ending::Done)), None);
    assert_eq!(open.close_silent(caught_up(DEADLINE.after(MARGIN))), []);
}

#[test]
fn silence_counts_once_the_margin_is_over() {
    let mut open = open();
    let end = DEADLINE.after(MARGIN);
    let just_before = Timestamp(end.0 - 1);

    assert!(!open.is_overdue(just_before));
    assert_eq!(open.close_silent(caught_up(just_before)), []);

    assert!(open.is_overdue(end));
    assert_eq!(open.close_silent(caught_up(end)), [ID]);
    assert_eq!(open.hear(&outcome(ID, Ending::Done)), None);
    assert!(!open.is_overdue(end));
}

#[test]
fn the_outcome_of_another_module_changes_nothing() {
    let mut open = open();
    assert_eq!(open.hear(&outcome(IntentionId(2), Ending::Done)), None);
    assert_eq!(
        open.hear(&outcome(ID, Ending::Failed)),
        Some(Ending::Failed)
    );
}
