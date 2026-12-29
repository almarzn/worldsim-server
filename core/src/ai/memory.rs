use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroUsize};

use super::Score;
use crate::{TICKS_PER_SECOND, Tick};

/// How well one character remembers. The universe chooses it, per character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Retention {
    half_life: NonZeroU32,
    forget_below: Score,
    capacity: NonZeroUsize,
}

/// A retention that would remember too long. A character's memory in the zone is short, so that
/// long memory stays in the slow modules (rule 14): a trace learned with certainty 1 must be
/// forgotten [`Retention::LONGEST`] ticks later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetentionTooLong;

impl Retention {
    /// The ticks of 10 minutes.
    pub const LONGEST: u64 = 10 * 60 * TICKS_PER_SECOND;

    /// Certainty halves every `half_life` ticks. Below `forget_below`, a trace is forgotten, so
    /// 0 never forgets and is refused. Beyond `capacity` subjects, the least certain is
    /// forgotten.
    pub fn new(
        half_life: NonZeroU32,
        forget_below: Score,
        capacity: NonZeroUsize,
    ) -> Result<Self, RetentionTooLong> {
        let surest = Trace {
            subject: (),
            known: (),
            at: Tick(0),
            certainty: Score::ONE,
        };
        let left = certainty_at(&surest, Tick(Self::LONGEST), half_life);
        if left >= forget_below {
            return Err(RetentionTooLong);
        }
        Ok(Self {
            half_life,
            forget_below,
            capacity,
        })
    }
}

/// What was last known about one subject.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace<K, V> {
    pub subject: K,
    pub known: V,
    pub at: Tick,
    /// How sure the character was at `at`.
    pub certainty: Score,
}

/// What one character remembers: at most one [`Trace`] per subject.
#[derive(Clone, Debug, PartialEq)]
pub struct Memory<K, V> {
    retention: Retention,
    traces: BTreeMap<K, Trace<K, V>>,
}

impl<K: Copy + Ord, V> Memory<K, V> {
    pub fn new(retention: Retention) -> Self {
        Self {
            retention,
            traces: BTreeMap::new(),
        }
    }

    /// Keeps the more certain of this trace and the one already held about its subject. Equally
    /// certain, the later one wins, then the greater `known`. Beyond the capacity, the least
    /// certain subject is forgotten, and among equals the greatest one.
    ///
    /// All zones share one tick counter, so `trace.at` is never ahead of it.
    pub fn learn(&mut self, trace: Trace<K, V>)
    where
        V: Ord,
    {
        let half_life = self.retention.half_life;
        let rank = |t: &Trace<K, V>| (Strength::of(t, half_life), t.at);
        if let Some(held) = self.traces.get(&trace.subject)
            && (rank(held), &held.known) >= (rank(&trace), &trace.known)
        {
            return;
        }
        self.traces.insert(trace.subject, trace);
        if self.traces.len() > self.retention.capacity.get() {
            let least = self
                .traces
                .values()
                .min_by_key(|t| (Strength::of(t, half_life), Reverse(t.subject)))
                .map(|t| t.subject);
            if let Some(least) = least {
                self.traces.remove(&least);
            }
        }
    }

    /// The trace about `subject` and its certainty at `now`. `None` once faded.
    pub fn recall(&self, subject: K, now: Tick) -> Option<(&Trace<K, V>, Score)> {
        self.remembered(self.traces.get(&subject)?, now)
    }

    /// Everything still remembered, by subject, with its certainty at `now`.
    pub fn all(&self, now: Tick) -> impl Iterator<Item = (&Trace<K, V>, Score)> {
        self.traces
            .values()
            .filter_map(move |trace| self.remembered(trace, now))
    }

    /// The same, to save it. To put it back, [`learn`](Self::learn) each one again.
    pub fn traces(&self, now: Tick) -> Vec<Trace<K, V>>
    where
        V: Clone,
    {
        self.all(now).map(|(trace, _)| trace.clone()).collect()
    }

    /// Frees what has faded at `now`. It shows nothing different from then on.
    pub fn forget_faded(&mut self, now: Tick) {
        let retention = self.retention;
        self.traces.retain(|_, trace| {
            certainty_at(trace, now, retention.half_life) >= retention.forget_below
        });
    }

    fn remembered<'a>(
        &self,
        trace: &'a Trace<K, V>,
        now: Tick,
    ) -> Option<(&'a Trace<K, V>, Score)> {
        let certainty = certainty_at(trace, now, self.retention.half_life);
        (certainty >= self.retention.forget_below).then_some((trace, certainty))
    }
}

/// Splits a duration into whole half-lives and the part of one that is left, from 0 to below 1.
fn half_lives(ticks: u64, half_life: NonZeroU32) -> (u64, f64) {
    let length = u64::from(half_life.get());
    let rest = u32::try_from(ticks % length).unwrap_or_default();
    (ticks / length, f64::from(rest) / f64::from(half_life.get()))
}

fn certainty_at<K, V>(trace: &Trace<K, V>, now: Tick, half_life: NonZeroU32) -> Score {
    let (whole, part) = half_lives(now.0.saturating_sub(trace.at.0), half_life);
    let whole = f64::from(u32::try_from(whole).unwrap_or(u32::MAX));
    let value = f64::from(trace.certainty.get()) * (-part).exp2() * (-whole).exp2();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a faded value in 0..=1 stays in range"
    )]
    Score::new(value as f32)
}

/// Orders traces by how certain they are at any one time, since all fade at the same rate. It is
/// computed from each trace alone: comparing two traces at the later `at` would round differently
/// for each pair, and the order in which traces are learned could then change the result.
///
/// It is `certainty * 2^(at / half_life)` as an exponent and a mantissa, which cannot overflow.
/// Certainty 0 comes first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Strength(Option<(u128, u64)>);

impl Strength {
    fn of<K, V>(trace: &Trace<K, V>, half_life: NonZeroU32) -> Self {
        const MANTISSA_BITS: u32 = f64::MANTISSA_DIGITS - 1;
        let certainty = f64::from(trace.certainty.get());
        if certainty <= 0.0 {
            return Self(None);
        }
        let (whole, part) = half_lives(trace.at.0, half_life);
        let bits = (certainty * part.exp2()).to_bits();
        let exponent = u128::from(whole) + u128::from(bits >> MANTISSA_BITS);
        Self(Some((exponent, bits & ((1 << MANTISSA_BITS) - 1))))
    }
}
