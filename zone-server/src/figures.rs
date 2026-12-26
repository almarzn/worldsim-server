//! How long the ticks take.

use std::{fmt, time::Duration};

/// The times of the ticks since the last report.
#[derive(Default)]
pub struct Figures(Vec<Duration>);

/// Half of the ticks took `median` or less, 99 in 100 took `high` or less.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub ticks: usize,
    pub median: Duration,
    pub high: Duration,
    pub worst: Duration,
}

impl Figures {
    pub fn add(&mut self, tick: Duration) {
        self.0.push(tick);
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// The figures of the ticks added, which are then forgotten. `None` if there is none.
    pub fn take(&mut self) -> Option<Report> {
        self.0.sort_unstable();
        let ticks = self.0.len();
        let at = |percent: usize| {
            self.0
                .get((ticks * percent).div_ceil(100).saturating_sub(1))
        };
        let report = Report {
            ticks,
            median: *at(50)?,
            high: *at(99)?,
            worst: *at(100)?,
        };
        self.0.clear();
        Some(report)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        write!(
            f,
            "{} ticks, 50% {:.2} ms, 99% {:.2} ms, worst {:.2} ms",
            self.ticks,
            ms(self.median),
            ms(self.high),
            ms(self.worst)
        )
    }
}
