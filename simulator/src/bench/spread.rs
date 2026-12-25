use std::collections::BTreeMap;

/// Each step is this much larger than the one before, so a percentile is right within 2%.
const STEP: f64 = 1.02;

/// How many values of each size, in little memory however many there are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spread {
    /// Values of 0 or less.
    zeros: u64,
    /// By the power of [`STEP`] just above the value.
    steps: BTreeMap<i32, u64>,
    count: u64,
    most: f64,
}

impl Spread {
    /// A value that is not a number is left out.
    pub fn add(&mut self, value: f64) {
        if value.is_nan() {
            return;
        }
        self.count += 1;
        self.most = self.most.max(value);
        if value > 0.0 {
            #[expect(clippy::cast_possible_truncation, reason = "a few thousand steps")]
            let step = value.log(STEP).ceil() as i32;
            *self.steps.entry(step).or_default() += 1;
        } else {
            self.zeros += 1;
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.zeros += other.zeros;
        self.count += other.count;
        self.most = self.most.max(other.most);
        for (step, count) in &other.steps {
            *self.steps.entry(*step).or_default() += count;
        }
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn most(&self) -> f64 {
        self.most
    }

    /// The value that `percent` out of 100 are within. 0 without any value.
    pub fn percentile(&self, percent: u8) -> f64 {
        let rank = (self.count * u64::from(percent)).div_ceil(100);
        let mut seen = self.zeros;
        if seen >= rank {
            return 0.0;
        }
        for (step, count) in &self.steps {
            seen += count;
            if seen >= rank {
                return STEP.powi(*step).min(self.most);
            }
        }
        self.most
    }
}
