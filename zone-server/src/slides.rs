//! The rides of the traffic that a crash pushed off their way. The traffic keeps the place of each on its lane. The ride
//! slides, stands for a moment, then goes back the way it came to that place, and drives on.

use std::collections::BTreeMap;

use worldsim_core::{Lean, Record, Ride, RideState, TICKS_PER_SECOND, Traffic, Vec3};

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
    /// Where it came by, from its place on the lane. No wall is on this way, as it might be on the straight one.
    way: Vec<RideState>,
    /// Ticks since it stands.
    stood: u64,
    slides: bool,
}

impl Slide {
    /// Whether it goes back at last, whatever is in its way.
    fn gives_up_waiting(&self) -> bool {
        self.stood >= STANDS_FOR + WAITS_FOR
    }

    fn note(&mut self) {
        let last = self.way.last().map(|state| state.position);
        if last.is_none_or(|last| self.at.gone(last) >= BACK) {
            self.way.push(self.at.state);
        }
    }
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

    /// Those that can touch others of the traffic, which keep apart by themselves on their lanes.
    pub(crate) fn numbers(&self) -> impl Iterator<Item = usize> + '_ {
        let all = self.0.iter().filter(|(_, slide)| !slide.gives_up_waiting());
        all.map(|(&number, _)| number)
    }

    /// The rides with the numbers `gone`, lowest first and none of them here, have left the traffic.
    pub(crate) fn move_up(&mut self, gone: &[usize]) {
        let before = |number| gone.partition_point(|&one| one < number);
        let slides = std::mem::take(&mut self.0).into_iter();
        self.0 = slides
            .map(|(number, slide)| (number - before(number), slide))
            .collect();
    }

    /// What the zone that a ride goes to needs of its slide.
    pub(crate) fn save(&self, number: usize) -> Option<Record> {
        self.0.get(&number).map(Slide::save)
    }

    /// A ride has come with its slide. One that makes no sense is back in its place at once.
    pub(crate) fn resume(&mut self, traffic: &mut dyn Traffic, number: usize, saved: &Record) {
        if let Some(slide) = Slide::resume(traffic.ride(number), saved) {
            traffic.hold(number, true);
            self.0.insert(number, slide);
        }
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
        traffic.hold(number, true);
        let slide = self.0.entry(number).or_insert_with(|| Slide {
            at: hit,
            way: Vec::new(),
            stood: 0,
            slides: true,
        });
        slide.note();
        knock(world, &mut slide.at, after);
        slide.stood = 0;
        slide.slides = true;
    }

    /// One tick. `free` says whether a ride can be somewhere without touching anything but the traffic.
    pub(crate) fn step(
        &mut self,
        world: &World,
        traffic: &mut dyn Traffic,
        free: impl Fn(&Placed) -> bool,
    ) {
        if self.0.is_empty() {
            return;
        }
        // Where everyone sees them.
        let mut shown: Vec<Placed> = traffic
            .states()
            .iter()
            .enumerate()
            .map(|(number, state)| Placed {
                ride: *traffic.ride(number),
                state: *self.shown(number, state),
            })
            .collect();
        self.0.retain(|&number, one| {
            let stays = one.step(world, |there| {
                let mut others = shown.iter().enumerate();
                free(there) && others.all(|(other, at)| other == number || !there.touches(at))
            });
            shown[number] = one.at;
            if !stays {
                traffic.hold(number, false);
            }
            stays
        });
    }
}

fn save(state: &RideState) -> Record {
    Record::default()
        .with(1, &state.position)
        .with(2, &state.velocity)
        .with(3, &state.heading)
}

fn resume(ride: &Ride, saved: &Record) -> Option<RideState> {
    let state = RideState {
        kind: ride.kind,
        position: saved.get(1)?,
        velocity: saved.get(2)?,
        heading: saved.get(3)?,
        lean: Lean::default(),
    };
    let (at, goes) = (state.position, state.velocity);
    let numbers = [at.x, at.y, at.z, goes.x, goes.y, goes.z, state.heading];
    numbers.iter().all(|it| it.is_finite()).then_some(state)
}

impl Slide {
    fn save(&self) -> Record {
        let way: Vec<Record> = self.way.iter().map(save).collect();
        Record::default()
            .with(1, &save(&self.at.state))
            .with(2, &way)
            .with(3, &self.stood)
            .with(4, &self.slides)
    }

    fn resume(ride: &Ride, saved: &Record) -> Option<Self> {
        let way = saved.get::<Vec<Record>>(2)?;
        Some(Self {
            at: Placed {
                ride: *ride,
                state: resume(ride, &saved.get(1)?)?,
            },
            way: way
                .iter()
                .map(|one| resume(ride, one))
                .collect::<Option<_>>()?,
            stood: saved.get(3)?,
            slides: saved.get(4)?,
        })
    }

    /// `false` once it is back in its place.
    fn step(&mut self, world: &World, free: impl Fn(&Placed) -> bool) -> bool {
        if self.slides {
            self.slides = slide(world, &mut self.at);
            self.note();
            return true;
        }
        self.stood = self.stood.saturating_add(1);
        self.at.state.velocity = Vec3::default();
        if self.stood < STANDS_FOR {
            return true;
        }
        let Some(goal) = self.way.last() else {
            return false;
        };
        let there = Placed {
            state: toward(&self.at.state, goal),
            ..self.at
        };
        if !self.gives_up_waiting() {
            if !free(&there) {
                return true;
            }
            // On its way, it waits anew for whatever comes next.
            self.stood = STANDS_FOR;
        }
        if there.state.position == goal.position {
            self.way.pop();
        }
        self.at = there;
        !self.way.is_empty()
    }
}

/// One tick of the way from `state` to `goal`, turning in proportion.
fn toward(state: &RideState, goal: &RideState) -> RideState {
    let (from, to) = (state.position, goal.position);
    let (east, north, up) = (to.x - from.x, to.y - from.y, to.z - from.z);
    let far = east.hypot(north);
    if far <= BACK {
        return RideState {
            velocity: Vec3::default(),
            ..*goal
        };
    }
    let share = BACK / far;
    let turn = goal.heading - state.heading;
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
        lean: goal.lean,
        ..*state
    }
}
