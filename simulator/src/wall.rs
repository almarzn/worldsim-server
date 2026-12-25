//! The real clock, for the programs that run on a real network.

use std::time::{Duration, Instant};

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
