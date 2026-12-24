use std::num::{NonZeroU32, NonZeroUsize};

use worldsim_core::ai::{Memory, Retention, RetentionTooLong, Score, Trace};
use worldsim_core::{TICKS_PER_SECOND, Tick};

const HALF_LIFE: u32 = 10;

fn retention(capacity: usize) -> Retention {
    Retention::new(
        NonZeroU32::new(HALF_LIFE).unwrap(),
        Score::new(0.2),
        NonZeroUsize::new(capacity).unwrap(),
    )
    .unwrap()
}

fn built(half_life: u32, forget_below: f32) -> Result<Retention, RetentionTooLong> {
    Retention::new(
        NonZeroU32::new(half_life).unwrap(),
        Score::new(forget_below),
        NonZeroUsize::new(4).unwrap(),
    )
}

fn trace(subject: u8, known: char, at: u64, certainty: f32) -> Trace<u8, char> {
    Trace {
        subject,
        known,
        at: Tick(at),
        certainty: Score::new(certainty),
    }
}

fn memory(capacity: usize, traces: &[Trace<u8, char>]) -> Memory<u8, char> {
    let mut memory = Memory::new(retention(capacity));
    for &t in traces {
        memory.learn(t);
    }
    memory
}

/// Subject, what is known and certainty at `now`, for everything remembered.
fn shown(memory: &Memory<u8, char>, now: u64) -> Vec<(u8, char, f32)> {
    memory
        .all(Tick(now))
        .map(|(t, certainty)| (t.subject, t.known, certainty.get()))
        .collect()
}

fn recalled(memory: &Memory<u8, char>, subject: u8, now: u64) -> Option<(char, f32)> {
    memory
        .recall(subject, Tick(now))
        .map(|(t, certainty)| (t.known, certainty.get()))
}

#[test]
fn certainty_halves_every_half_life() {
    let memory = memory(4, &[trace(1, 'a', 100, 1.0)]);
    for (now, expected) in [(0, 1.0), (100, 1.0), (110, 0.5), (120, 0.25)] {
        assert_eq!(recalled(&memory, 1, now), Some(('a', expected)), "at {now}");
    }
    // 2^-0.5
    let (_, between) = recalled(&memory, 1, 105).unwrap();
    assert!((between - 0.707_106_77).abs() < 1e-6, "{between}");
    assert_eq!(recalled(&memory, 2, 100), None);
}

#[test]
fn a_new_sighting_starts_again() {
    let mut memory = memory(4, &[trace(1, 'a', 0, 1.0)]);
    assert_eq!(recalled(&memory, 1, 20), Some(('a', 0.25)));
    memory.learn(trace(1, 'b', 20, 1.0));
    assert_eq!(recalled(&memory, 1, 20), Some(('b', 1.0)));
    assert_eq!(recalled(&memory, 1, 30), Some(('b', 0.5)));
}

#[test]
fn a_rumor_does_not_erase_a_sighting() {
    let mut memory = memory(4, &[trace(1, 's', 0, 1.0)]);
    // At 10 the sighting is worth 0.5.
    memory.learn(trace(1, 'r', 10, 0.4));
    memory.learn(trace(2, 'r', 10, 0.4));
    assert_eq!(shown(&memory, 10), [(1, 's', 0.5), (2, 'r', 0.4)]);
    // A stronger rumor than what is left of the sighting replaces it.
    memory.learn(trace(1, 'n', 10, 0.6));
    assert_eq!(recalled(&memory, 1, 10), Some(('n', 0.6)));
}

#[test]
fn equally_certain_traces_are_settled_by_time_then_by_what_is_known() {
    let earlier = trace(1, 'z', 0, 1.0);
    let later = trace(1, 'a', 10, 0.5);
    for traces in [[earlier, later], [later, earlier]] {
        assert_eq!(recalled(&memory(4, &traces), 1, 10), Some(('a', 0.5)));
    }
    let (low, high) = (trace(1, 'a', 5, 0.8), trace(1, 'b', 5, 0.8));
    for traces in [[low, high], [high, low]] {
        assert_eq!(recalled(&memory(4, &traces), 1, 5), Some(('b', 0.8)));
    }
}

#[test]
fn over_capacity_the_least_certain_goes() {
    let mut memory = memory(2, &[trace(1, 'a', 0, 0.5), trace(2, 'b', 0, 0.9)]);
    memory.learn(trace(3, 'c', 0, 0.7));
    assert_eq!(shown(&memory, 0), [(2, 'b', 0.9), (3, 'c', 0.7)]);
    memory.learn(trace(4, 'd', 0, 0.3));
    assert_eq!(shown(&memory, 0), [(2, 'b', 0.9), (3, 'c', 0.7)]);
    // Age counts: at 10, `b` is worth 0.45 and `c` 0.35.
    memory.learn(trace(5, 'e', 10, 0.4));
    assert_eq!(shown(&memory, 10), [(2, 'b', 0.45), (5, 'e', 0.4)]);
}

#[test]
fn over_capacity_among_equals_the_greatest_subject_goes() {
    let (one, two) = (trace(1, 'a', 0, 0.5), trace(2, 'b', 0, 0.5));
    for traces in [[one, two], [two, one]] {
        assert_eq!(shown(&memory(1, &traces), 0), [(1, 'a', 0.5)]);
    }
}

/// Every order of the traces, each used `uses[i]` times.
fn orders(traces: &[Trace<u8, char>], uses: &mut [u8]) -> Vec<Vec<Trace<u8, char>>> {
    let mut all = Vec::new();
    for i in 0..traces.len() {
        if uses[i] > 0 {
            uses[i] -= 1;
            for mut order in orders(traces, uses) {
                order.push(traces[i]);
                all.push(order);
            }
            uses[i] += 1;
        }
    }
    if all.is_empty() {
        all.push(Vec::new());
    }
    all
}

#[test]
fn order_and_repeats_change_nothing() {
    // Two traces about 1 are equally certain, two subjects too, and three subjects for two places.
    let traces = [
        trace(1, 's', 0, 1.0),
        trace(1, 'r', 10, 0.5),
        trace(2, 'x', 10, 0.5),
        trace(3, 'w', 3, 0.3),
        trace(3, 'v', 20, 0.3),
    ];
    for (capacity, expected) in [
        (2, vec![(1, 'r', 0.25), (3, 'v', 0.3)]),
        (3, vec![(1, 'r', 0.25), (2, 'x', 0.25), (3, 'v', 0.3)]),
    ] {
        let first = memory(capacity, &traces);
        assert_eq!(shown(&first, 20), expected);
        for order in orders(&traces, &mut [2, 1, 1, 2, 1]) {
            assert_eq!(memory(capacity, &order), first, "{order:?}");
        }
    }
}

#[test]
fn a_memory_is_carried_over_by_learning_all_of_it() {
    let original = memory(
        3,
        &[
            trace(1, 'a', 0, 1.0),
            trace(2, 'b', 7, 0.9),
            trace(3, 'c', 12, 0.3),
        ],
    );
    let mut carried = Memory::new(retention(3));
    for (t, _) in original.all(Tick(15)) {
        carried.learn(*t);
    }
    for now in 15..60 {
        assert_eq!(shown(&carried, now), shown(&original, now), "at {now}");
    }
}

#[test]
fn what_has_faded_does_not_show_whether_or_not_it_was_freed() {
    // Worth 0.2, the limit, between ticks 23 and 24: 2^-2.3 is 0.203 and 2^-2.4 is 0.189.
    let kept = memory(4, &[trace(1, 'a', 0, 1.0), trace(2, 'b', 20, 1.0)]);
    let mut freed = kept.clone();
    freed.forget_faded(Tick(24));
    assert!(recalled(&kept, 1, 23).is_some());
    for memory in [&kept, &freed] {
        assert_eq!(recalled(memory, 1, 24), None);
        assert_eq!(recalled(memory, 2, 30), Some(('b', 0.5)));
        assert_eq!(shown(memory, 30), [(2, 'b', 0.5)]);
    }
    assert_ne!(freed, kept, "nothing was freed");
}

#[test]
fn extreme_times_neither_overflow_nor_come_back() {
    let last = u64::MAX;
    let mut memory = memory(4, &[trace(1, 'a', 0, 1.0), trace(2, 'b', last, 1.0)]);
    memory.learn(trace(1, 'c', last, 0.3));
    assert_eq!(shown(&memory, last), [(1, 'c', 0.3), (2, 'b', 1.0)]);
}

#[test]
fn the_longest_memory_is_ten_minutes() {
    assert_eq!(TICKS_PER_SECOND, 20);
    assert_eq!(Retention::LONGEST, 12_000);
}

#[test]
fn a_retention_that_remembers_after_ten_minutes_is_refused() {
    // Forgotten below 0.25, two half-lives: at 12000 that is exactly 0.25 with 6000, still
    // remembered, and 0.24994 with 5999.
    assert!(built(5999, 0.25).is_ok());
    assert_eq!(built(6000, 0.25), Err(RetentionTooLong));
    // One half-life of 12000 leaves 0.5 at 12000.
    assert!(built(12_000, 0.5_f32.next_up()).is_ok());
    assert_eq!(built(12_000, 0.5), Err(RetentionTooLong));
    assert_eq!(built(u32::MAX, 0.5), Err(RetentionTooLong));
}

#[test]
fn a_retention_that_never_forgets_is_refused() {
    // With a half-life of one tick, nothing is left of the certainty long before 12000.
    assert_eq!(built(1, 0.0), Err(RetentionTooLong));
    assert!(built(1, f32::MIN_POSITIVE).is_ok());
}

#[test]
fn with_the_longest_retention_nothing_is_remembered_after_ten_minutes() {
    // 2^(-11999/12000) is 0.500029, above the limit of 0.50000006.
    let mut memory = Memory::new(built(12_000, 0.5_f32.next_up()).unwrap());
    memory.learn(trace(1, 'a', 100, 1.0));
    assert!(recalled(&memory, 1, 100 + 11_999).is_some());
    for now in [100 + 12_000, 100 + 12_001, u64::MAX] {
        assert_eq!(recalled(&memory, 1, now), None, "at {now}");
        assert_eq!(shown(&memory, now), [], "at {now}");
    }
}
