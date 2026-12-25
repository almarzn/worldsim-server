//! The optimization harness: a crowd that can be recorded and played again, bad connections, and a judge that looks at
//! the screen of each simulated player.
//!
//! Everything starts from a [`Recording`]: when players come, where they want to go, when they leave. [`Pattern`] and
//! [`probes`] make one up, [`Recorder`] takes one from a running zone. The same one then loads a zone alone, or a whole
//! server through its gateways.
//!
//! [`Replay`] breaks the programs on purpose, and checks that nobody is lost or simulated twice.

mod crowd;
mod judge;
mod link;
mod pattern;
mod random;
mod recorder;
mod recording;
mod replay;
mod scene;
mod screen;
mod spread;
mod traffic;
mod truth;
mod zone;

pub use crowd::{Attendance, Crowd, Watch};
pub use judge::{Judge, Limits, Movement, Pace, Report};
pub use link::{Link, Quality};
pub use pattern::{Pattern, probes};
pub use recorder::Recorder;
pub use recording::{Act, Event, ReadError, Recording};
pub use replay::{Accident, Outcome, Replay};
pub use scene::{Scene, open_ground};
pub use screen::Screen;
pub use spread::Spread;
pub use traffic::{Heard, Traffic, ZoneTraffic};
pub use truth::Truth;
pub use zone::{Replayed, replay_zone};
