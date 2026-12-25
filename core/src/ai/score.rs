use super::{FactId, Facts};

/// Between 0 and 1, never NaN.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Score(f32);

impl Score {
    pub const ZERO: Score = Score(0.0);
    pub const ONE: Score = Score(1.0);

    /// Clamps to 0..=1. NaN and infinities give 0.
    pub fn new(value: f32) -> Self {
        if value.is_finite() {
            Self(value.clamp(0.0, 1.0))
        } else {
            Self::ZERO
        }
    }

    pub fn get(self) -> f32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Linear,
    Squared,
    SquareRoot,
    Smooth,
}

impl Curve {
    fn apply(self, x: f32) -> f32 {
        match self {
            Curve::Linear => x,
            Curve::Squared => x * x,
            Curve::SquareRoot => x.sqrt(),
            Curve::Smooth => x * x * (3.0 - 2.0 * x),
        }
    }
}

/// One fact, mapped from `from..=to` onto 0..=1, then bent. `from > to` means less is better.
///
/// `F` is a [`FactId`], or a fact's name while a tree is being described.
#[derive(Clone, Debug, PartialEq)]
pub struct Consideration<F = FactId> {
    pub(crate) fact: F,
    pub(crate) from: f32,
    pub(crate) to: f32,
    pub(crate) curve: Curve,
}

impl<F> Consideration<F> {
    pub fn new(fact: F, from: f32, to: f32, curve: Curve) -> Self {
        Self {
            fact,
            from,
            to,
            curve,
        }
    }
}

impl Consideration {
    pub fn score(&self, facts: &dyn Facts) -> Score {
        let value = facts.number(self.fact);
        if !value.is_finite() {
            return Score::ZERO;
        }
        let position = (value - self.from) / (self.to - self.from);
        if !position.is_finite() {
            return Score::ZERO;
        }
        Score::new(self.curve.apply(position.clamp(0.0, 1.0)))
    }
}

/// Weight times the geometric mean of the considerations. Any consideration at 0 is a veto.
#[derive(Clone, Debug, PartialEq)]
pub struct Utility<F = FactId> {
    pub(crate) weight: Score,
    pub(crate) considerations: Vec<Consideration<F>>,
}

impl<F> Default for Utility<F> {
    fn default() -> Self {
        Self::new(Score::ONE, Vec::new())
    }
}

impl<F> Utility<F> {
    pub fn new(weight: Score, considerations: Vec<Consideration<F>>) -> Self {
        Self {
            weight,
            considerations,
        }
    }
}

impl Utility {
    pub fn score(&self, facts: &dyn Facts) -> Score {
        if self.considerations.is_empty() {
            return self.weight;
        }
        let (mut product, mut count) = (1.0_f64, 0.0);
        for consideration in &self.considerations {
            product *= f64::from(consideration.score(facts).get());
            count += 1.0;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a mean of values in 0..=1 stays in range"
        )]
        let mean = product.powf(1.0 / count) as f32;
        Score::new(self.weight.get() * mean)
    }

    /// The best of a list, such as targets or abilities. Ties go to the first.
    /// `None` when no option scores above 0.
    pub fn best<F: Facts>(&self, options: &[F]) -> Option<(usize, Score)> {
        first_best(
            options
                .iter()
                .enumerate()
                .map(|(index, option)| (index, self.score(option))),
        )
    }
}

pub(crate) fn first_best<T>(options: impl Iterator<Item = (T, Score)>) -> Option<(T, Score)> {
    options.fold(None, |best, (option, score)| {
        if score > best.as_ref().map_or(Score::ZERO, |(_, s)| *s) {
            Some((option, score))
        } else {
            best
        }
    })
}
