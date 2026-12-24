use std::{error::Error, fmt, time::Duration};

/// How long before the deadline of an intention the zones stop carrying it out. A zone remembers how it ended until the
/// deadline.
///
/// It must be longer than the gap between two clocks, plus a handover, plus the time to send an outcome again until it
/// is stored (`proofs/intention`). It starts above the 10 s that a zone may take to come back after a crash, so that
/// most outcomes survive one.
pub const MARGIN: Duration = Duration::from_secs(15);

/// How far apart the clocks of two programs may be, the servers of the bus included. Well under [`MARGIN`].
pub const CLOCK_GAP: Duration = Duration::from_secs(5);

/// Milliseconds since the Unix epoch, on the clock of the program that writes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp(pub u64);

impl Timestamp {
    #[must_use]
    pub fn after(self, wait: Duration) -> Self {
        Self(self.0.saturating_add(millis(wait)))
    }

    #[must_use]
    pub fn before(self, wait: Duration) -> Self {
        Self(self.0.saturating_sub(millis(wait)))
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// How long an intention of one type lives. Longer than [`MARGIN`], and short.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Lifetime(Duration);

impl Lifetime {
    /// A new zone server reads again the intentions of this long ago.
    pub const MAX: Duration = Duration::from_mins(10);

    pub fn new(lifetime: Duration) -> Result<Self, InvalidLifetime> {
        let whole_millis = Duration::from_millis(millis(lifetime));
        if whole_millis <= MARGIN || lifetime > Self::MAX {
            return Err(InvalidLifetime(lifetime));
        }
        Ok(Self(whole_millis))
    }

    pub fn get(self) -> Duration {
        self.0
    }

    pub(crate) fn as_millis(self) -> u64 {
        millis(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidLifetime(pub Duration);

impl fmt::Display for InvalidLifetime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "an intention cannot live {:?}. Rule 14: its type sets a lifetime, more than {:?} and up to {:?}. Long memory stays in the module.",
            self.0,
            MARGIN,
            Lifetime::MAX
        )
    }
}

impl Error for InvalidLifetime {}

/// A point of the world, in meters. Always finite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    x: f32,
    y: f32,
    z: f32,
}

impl Position {
    pub fn new(x: f32, y: f32, z: f32) -> Result<Self, NotFinite> {
        if [x, y, z].iter().all(|c| c.is_finite()) {
            Ok(Self { x, y, z })
        } else {
            Err(NotFinite)
        }
    }

    pub fn x(self) -> f32 {
        self.x
    }

    pub fn y(self) -> f32 {
        self.y
    }

    pub fn z(self) -> f32 {
        self.z
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotFinite;

impl fmt::Display for NotFinite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a coordinate is not a finite number")
    }
}

impl Error for NotFinite {}
