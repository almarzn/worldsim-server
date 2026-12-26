//! What a universe plugs into the zone server to fill the world with characters.
//!
//! The universe says what a character wants, the zone server how it gets there: a universe knows neither the walls nor
//! the paths, and the zone server knows neither what a character is nor why it runs.

use crate::{EntityState, KindId, StanceId, Tick, Vec3};

pub trait Universe: Send {
    /// What a player is.
    fn player(&self) -> KindId;

    /// The stance that a player gets when it asks for `wished`. The usual one if a player cannot have it.
    fn player_stance(&self, wished: StanceId) -> StanceId;

    /// What an entity that looks like this can fire. `None` if it has nothing to fire, or not from the ride that it is
    /// in.
    fn ability(&self, own: &EntityState) -> Option<Ability>;

    /// A new character. The same `seed` gives the same one (rule 23).
    fn character(&self, seed: u64) -> Box<dyn Character>;

    /// Something that goes along the lanes. The same `seed` gives the same one (rule 23). `None` if nothing does.
    fn ride(&self, seed: u64) -> Option<Ride> {
        let _ = seed;
        None
    }

    /// How others notice an entity that looks like this. Asked for every entity, at every tick.
    fn signs(&self, state: &EntityState) -> Signs;
}

/// What goes along the lanes: a box, and how it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ride {
    pub kind: KindId,
    /// Meters, from front to back.
    pub length: f32,
    /// Meters.
    pub width: f32,
    /// Meters.
    pub height: f32,
    /// Meters per second. A lane may allow less.
    pub top_speed: f32,
    /// How fast it gains speed at most, in meters per second, per second.
    pub gains: f32,
    /// The same with a player at the reins, who may push it harder than the traffic does.
    pub most_gains: f32,
    /// How fast it usually loses speed, in meters per second, per second.
    pub brakes: f32,
    pub driving: Driving,
}

/// What a player can do with a ride, and what the ride does to those on foot. Every number is above 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Driving {
    /// How close to its box one gets in from, in meters.
    pub boards_from: f32,
    /// Below this speed one gets in, and below that one gets out, in meters per second.
    pub boards_below: f32,
    pub leaves_below: f32,
    /// It harms whoever it runs into from this speed on, in meters per second.
    pub harms_from: f32,
    /// From this one on, which is higher, it takes a whole health.
    pub kills_from: f32,
}

/// What an entity fires: a straight line that harms the first body on its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ability {
    /// Meters.
    pub range: f32,
    /// The health that it takes, in percent of a whole one.
    pub harm: u8,
    /// Ticks from one shot to the next.
    pub cooldown: u64,
    /// How the entity holds itself from a shot until it could fire again.
    pub stance: StanceId,
}

/// How far an entity is noticed, in meters. At 0, nobody pays attention to it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Signs {
    /// By those who look its way, with nothing in between.
    pub seen: f32,
    /// By everyone, through walls.
    pub heard: f32,
}

/// The mind of one character. The zone server keeps its body.
pub trait Character: Send {
    fn kind(&self) -> KindId;

    /// It has just noticed `other`. Called again for as long as it does, a few times per second.
    fn notice(&mut self, now: Tick, own: &EntityState, other: &EntityState, sense: Sense);

    /// A few times per second near a player, and less often elsewhere, after everything that it
    /// noticed. Time is what `now` says, not the number of calls.
    fn think(&mut self, now: Tick, own: &EntityState) -> Order;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sense {
    Sight,
    Hearing,
    /// It has just been harmed by it, wherever it is.
    Pain,
}

/// What a character wants its body to do. It holds until the next one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Order {
    pub go: Go,
    /// Meters per second. The body may not be that fast.
    pub speed: f32,
    pub stance: StanceId,
    /// On its guard: it also sees what is behind it.
    pub wary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    Stay,
    /// Here and there, with no goal.
    Wander,
    /// Up to `near` meters from a point, then it faces the point.
    To {
        goal: Vec3,
        near: f32,
    },
    AwayFrom(Places),
}

/// A few points, at most [`Places::MOST`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Places {
    points: [Vec3; Self::MOST],
    count: usize,
}

impl Places {
    pub const MOST: usize = 4;

    pub fn as_slice(&self) -> &[Vec3] {
        &self.points[..self.count]
    }
}

/// The first ones. The others are left out.
impl FromIterator<Vec3> for Places {
    fn from_iter<I: IntoIterator<Item = Vec3>>(points: I) -> Self {
        let mut places = Self::default();
        for (slot, point) in places.points.iter_mut().zip(points) {
            *slot = point;
            places.count += 1;
        }
        places
    }
}

impl From<Vec3> for Places {
    fn from(point: Vec3) -> Self {
        Self::from_iter([point])
    }
}
