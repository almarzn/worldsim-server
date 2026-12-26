//! The real clock, for the programs that run on a real network.

use std::hint::black_box;
use std::time::{Duration, Instant, SystemTime, SystemTimeError, UNIX_EPOCH};

/// Time since it was started, as the state machines of `network` take it.
#[derive(Clone, Copy, Debug)]
pub struct Wall(Instant);

impl Wall {
    #[expect(
        clippy::disallowed_methods,
        reason = "a program on a real network needs the real clock"
    )]
    pub fn start() -> Self {
        Self(Instant::now())
    }

    /// The time of the system. Only to know which tick it is: it can go back.
    #[expect(
        clippy::disallowed_methods,
        reason = "the zone server numbers its ticks from the same clock"
    )]
    pub fn since_unix_epoch() -> Result<Duration, SystemTimeError> {
        SystemTime::now().duration_since(UNIX_EPOCH)
    }

    /// How many times as long the same short work takes, at its slowest in 10 against its fastest. Close to 1 on a quiet
    /// machine. It takes about a tenth of a second.
    pub fn unsteadiness(self) -> f64 {
        let mut times: Vec<Duration> = (0..100)
            .map(|_| {
                let before = self.now();
                let mut work = 1_u64;
                for step in 0..300_000 {
                    work = black_box(work.wrapping_mul(31).wrapping_add(step));
                }
                self.now().saturating_sub(before)
            })
            .collect();
        times.sort_unstable();
        times[90].as_secs_f64() / times[0].as_secs_f64().max(1e-9)
    }

    pub fn now(self) -> Duration {
        self.0.elapsed()
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a program on a real network waits in real time"
    )]
    pub fn pause(duration: Duration) {
        std::thread::sleep(duration);
    }
}
