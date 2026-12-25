//! The rides of the traffic that a crash pushed off their way. The traffic keeps the place of each on its lane. The ride
//! slides, stands for a moment, then goes back to that place and drives on.

use std::collections::BTreeMap;

use worldsim_core::{RideState, TICKS_PER_SECOND, Traffic, Vec3};

use crate::{
    World,
    crash::{Placed, knock, slide},
};

/// How long a ride stands after a crash: 3 s.
const STANDS_FOR: u64 = 3 * TICKS_PER_SECOND;
/// How long it waits for its way back to be free, before it goes all the same: 20 s. Two rides could wait for each other.
const WAITS_FOR: u64 = 20 * TICKS_PER_SECOND;
/// How far it goes back in a tick, in meters: 2 m/s.
#[expect(clippy::cast_precision_loss, reason = "20 is exact")]
const BACK: f32 = 2.0 / TICKS_PER_SECOND as f32;

struct Slide {
    at: Placed,
    /// Ticks since it stands.
    stood: u64,
    slides: bool,
}

/// By the numbers of the rides in the traffic.
#[derive(Default)]
pub(crate) struct Slides(BTreeMap<usize, Slide>);

impl Slides {
    /// Where a ride of the traffic is for everyone.
    pub(crate) fn shown<'a>(&'a self, number: usize, on_lane: &'a RideState) -> &'a RideState {
        self.0.get(&number).map_or(on_lane, |slide| &slide.at.state)
    }

    pub(crate) fn boxes(&self) -> impl Iterator<Item = &Placed> {
        self.0.values().map(|slide| &slide.at)
    }

    pub(crate) fn sliding(&self) -> impl Iterator<Item = usize> + '_ {
        let sliding = self.0.iter().filter(|(_, slide)| slide.slides);
        sliding.map(|(&number, _)| number)
    }

    /// `hit` is where the ride was for everyone, and `after` what the crash did to it.
    pub(crate) fn knock(
        &mut self,
        world: &World,
        traffic: &mut dyn Traffic,
        number: usize,
        hit: Placed,
        after: RideState,
    ) {
        let mut at = hit;
        knock(world, &mut at, after);
        traffic.hold(number, true);
        let slide = Slide {
            at,
            stood: 0,
            slides: true,
        };
        self.0.insert(number, slide);
    }

    /// One tick. `free` says whether a ride of the traffic can be somewhere without touching anything.
    pub(crate) fn step(
        &mut self,
        world: &World,
        traffic: &mut dyn Traffic,
        free: impl Fn(&dyn Traffic, usize, &Placed) -> bool,
    ) {
        self.0.retain(|&number, one| {
            if one.slides {
                one.slides = slide(world, &mut one.at);
                return true;
            }
            one.stood += 1;
            one.at.state.velocity = Vec3::default();
            if one.stood < STANDS_FOR {
                return true;
            }
            let home = traffic.states()[number];
            let next = toward(&one.at.state, &home);
            let there = Placed {
                state: next,
                ..one.at
            };
            if one.stood < STANDS_FOR + WAITS_FOR && !free(traffic, number, &there) {
                return true;
            }
            // Once on its way, it waits anew for whatever comes next.
            if one.stood < STANDS_FOR + WAITS_FOR {
                one.stood = STANDS_FOR;
            }
            one.at.state = next;
            let back = next.position == home.position;
            if back {
                traffic.hold(number, false);
            }
            !back
        });
    }
}

/// One tick of the way from `state` to `home`, turning in proportion.
fn toward(state: &RideState, home: &RideState) -> RideState {
    let (from, to) = (state.position, home.position);
    let (east, north, up) = (to.x - from.x, to.y - from.y, to.z - from.z);
    let far = east.hypot(north);
    if far <= BACK {
        return RideState {
            velocity: Vec3::default(),
            ..*home
        };
    }
    let share = BACK / far;
    let turn = home.heading - state.heading;
    let turn = turn.sin().atan2(turn.cos());
    #[expect(clippy::cast_precision_loss, reason = "20 is exact")]
    let per_second = share * TICKS_PER_SECOND as f32;
    RideState {
        position: Vec3::new(
            from.x + east * share,
            from.y + north * share,
            from.z + up * share,
        ),
        velocity: Vec3::new(east * per_second, north * per_second, 0.0),
        heading: state.heading + turn * share,
        ..*state
    }
}
