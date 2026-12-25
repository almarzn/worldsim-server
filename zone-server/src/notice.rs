//! What the characters see and hear.

use worldsim_core::{EntityState, Sense, Signs, TICKS_PER_SECOND, Universe, Vec3};
use worldsim_navigation::Collisions;

use crate::Body;

/// Ticks from one look of a character to its next: 5 looks per second.
pub(crate) const LOOK_EVERY: u64 = TICKS_PER_SECOND / 5;
/// Where the eyes are, as a share of the height of the body: 1.6 m of 1.8 m.
const EYES: f32 = 8.0 / 9.0;
/// The cosine of the widest angle from the heading that is still seen: 100 degrees.
const WIDEST: f32 = -0.173_648_18;
/// The most rays of one look, so that a crowd in which all are worth a look costs no more.
const RAYS: usize = 4;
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
    heard: bool,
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
    /// The rays go first to those that would not be noticed without one, nearest first.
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
            let heard = distance <= shown.signs.heard;
            if distance <= shown.signs.seen
                && (wary || east * cos + north * sin >= WIDEST * east.hypot(north))
            {
                glimpses.push(Glimpse {
                    heard,
                    distance,
                    state: other,
                });
            } else if heard {
                notice(other, Sense::Hearing);
            }
        }
        // Only the ones that get a ray need to come first.
        let first = |a: &Glimpse, b: &Glimpse| {
            a.heard
                .cmp(&b.heard)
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
            } else if glimpse.heard {
                notice(glimpse.state, Sense::Hearing);
            }
        }
    }
}
