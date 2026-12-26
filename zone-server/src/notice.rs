//! What the characters see and hear.

use worldsim_core::{EntityState, Sense, Signs, StanceId, Universe, Vec3};
use worldsim_navigation::Collisions;

use crate::Body;

/// Where the eyes are, as a share of the height of the body: 1.6 m of 1.8 m.
pub(crate) const EYES: f32 = 8.0 / 9.0;
/// The cosine of the widest angle from the heading that is still seen: 100 degrees.
const WIDEST: f32 = -0.173_648_18;
/// The most rays of one look, so that a crowd in which all are worth a look costs no more.
const RAYS: usize = 4;
/// The most in one stance that one look only hears, the clearest first. In a battle everybody around
/// is loud. By stance, so that screams nearby do not drown a shot.
const VOICES: usize = 8;
/// The side of a cell, in meters.
pub(crate) const CELL: f32 = 16.0;
/// Entities noticed from farther than this are few, and every look goes through them all.
const FAR: f32 = 64.0;

/// Row, then column.
type Cell = (i32, i32);

struct Shown {
    state: EntityState,
    signs: Signs,
}

/// One entity that may be seen, if a ray says so.
struct Glimpse<'a> {
    /// How clearly it is heard, if it is.
    voice: Option<f32>,
    distance: f32,
    state: &'a EntityState,
}

/// The entities of one tick that can be noticed at all, by where they are.
pub(crate) struct Noteworthy {
    /// In the order of the cells.
    near: Vec<(Cell, Shown)>,
    far: Vec<Shown>,
    /// The farthest that any of the near ones is noticed from.
    reach: f32,
}

/// The eyes of a body that stands on `feet`.
pub(crate) fn eyes(body: Body, feet: Vec3) -> Vec3 {
    Vec3::new(feet.x, feet.y, feet.z + body.height() * EYES)
}

/// The row or column of the cell that `value` is in.
pub(crate) fn along(value: f32) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map is a few kilometers wide"
    )]
    let cell = (value / CELL).floor() as i32;
    cell
}

/// For each stance, the clearest that are only heard, each with the share of its range that it is
/// away, the clearest first.
#[derive(Default)]
struct Voices<'a>(Vec<(StanceId, Vec<(f32, &'a EntityState)>)>);

impl<'a> Voices<'a> {
    fn add(&mut self, share: f32, state: &'a EntityState) {
        let known = self
            .0
            .iter()
            .position(|(stance, _)| *stance == state.stance);
        let at = known.unwrap_or_else(|| {
            self.0.push((state.stance, Vec::with_capacity(VOICES + 1)));
            self.0.len() - 1
        });
        let clearest = &mut self.0[at].1;
        let rank = clearest.partition_point(|(other, voice)| {
            (other.total_cmp(&share))
                .then(voice.id.cmp(&state.id))
                .is_lt()
        });
        if rank < VOICES {
            clearest.insert(rank, (share, state));
            clearest.truncate(VOICES);
        }
    }
}

impl Noteworthy {
    pub(crate) fn new(universe: &dyn Universe, states: &[EntityState]) -> Self {
        let mut near = Vec::new();
        let mut far = Vec::new();
        let mut reach: f32 = 0.0;
        for &state in states {
            let signs = universe.signs(&state);
            if !(signs.seen > 0.0 || signs.heard > 0.0) {
                continue;
            }
            let shown = Shown { state, signs };
            let range = signs.seen.max(signs.heard);
            if range > FAR {
                far.push(shown);
            } else {
                reach = reach.max(range);
                let cell = (along(state.position.y), along(state.position.x));
                near.push((cell, shown));
            }
        }
        near.sort_by_key(|(cell, shown)| (*cell, shown.state.id));
        Self { near, far, reach }
    }

    /// Everything close enough to be noticed from `at`, and some that is not.
    fn around(&self, at: Vec3) -> impl Iterator<Item = &Shown> {
        let reach = self.reach;
        let columns = (along(at.x - reach), along(at.x + reach));
        let near = (along(at.y - reach)..=along(at.y + reach)).flat_map(move |row| {
            let first = self
                .near
                .partition_point(|(cell, _)| *cell < (row, columns.0));
            self.near[first..]
                .iter()
                .take_while(move |(cell, _)| *cell <= (row, columns.1))
                .map(|(_, shown)| shown)
        });
        near.chain(&self.far)
    }

    /// One look around by the entity `own`. Calls `notice` once for each entity that it notices.
    ///
    /// The rays go first to those that would not be noticed without one, nearest first. Of those that
    /// are only heard, it notices the clearest.
    pub(crate) fn look(
        &self,
        collisions: &dyn Collisions,
        body: Body,
        own: &EntityState,
        wary: bool,
        mut notice: impl FnMut(&EntityState, Sense),
    ) {
        let (sin, cos) = own.heading.sin_cos();
        let mut glimpses: Vec<Glimpse> = Vec::new();
        // A share of how far each one carries, so that a loud noise far away beats a scream nearby.
        let mut voices = Voices::default();
        for shown in self.around(own.position) {
            let other = &shown.state;
            if other.id == own.id {
                continue;
            }
            let (east, north, up) = (
                other.position.x - own.position.x,
                other.position.y - own.position.y,
                other.position.z - own.position.z,
            );
            let distance = (east * east + north * north + up * up).sqrt();
            let voice = (distance <= shown.signs.heard).then_some(distance / shown.signs.heard);
            if distance <= shown.signs.seen
                && (wary || east * cos + north * sin >= WIDEST * east.hypot(north))
            {
                glimpses.push(Glimpse {
                    voice,
                    distance,
                    state: other,
                });
            } else if let Some(voice) = voice {
                voices.add(voice, other);
            }
        }
        // Only the ones that get a ray need to come first.
        let first = |a: &Glimpse, b: &Glimpse| {
            a.voice
                .is_some()
                .cmp(&b.voice.is_some())
                .then(a.distance.total_cmp(&b.distance))
                .then(a.state.id.cmp(&b.state.id))
        };
        if glimpses.len() > RAYS {
            glimpses.select_nth_unstable_by(RAYS - 1, first);
        }
        for (number, glimpse) in glimpses.into_iter().enumerate() {
            let seen = number < RAYS
                && collisions
                    .first_hit(eyes(body, own.position), eyes(body, glimpse.state.position))
                    .is_none();
            if seen {
                notice(glimpse.state, Sense::Sight);
            } else if let Some(voice) = glimpse.voice {
                voices.add(voice, glimpse.state);
            }
        }
        for (_, other) in voices.0.into_iter().flat_map(|(_, clearest)| clearest) {
            notice(other, Sense::Hearing);
        }
    }
}
