//! What the characters see and hear.

use std::cmp::Ordering;

use worldsim_core::{Description, EntityState, Sense, Signs, StanceId, Universe, Vec3};
use worldsim_navigation::Collisions;

use crate::Body;

/// Where the eyes are, as a share of the height of the body: 1.6 m of 1.8 m.
pub(crate) const EYES: f32 = 8.0 / 9.0;
/// The cosine of the widest angle from the heading that is still seen: 100 degrees.
const WIDEST: f32 = -0.173_648_18;
/// The most rays of one look, so that a crowd in which all are worth a look costs no more.
const RAYS: usize = 4;
/// The rays that those who are sought cannot take from the others: someone with a weapon still shows in a crowd that
/// fits the description.
const RAYS_FOR_OTHERS: usize = 2;
/// The most in one stance that one look only hears, the clearest first. In a battle everybody around
/// is loud. By stance, so that screams nearby do not drown a shot.
const VOICES: usize = 8;
/// The side of a cell, in meters.
pub(crate) const CELL: f32 = 16.0;
/// Entities noticed from farther than this are few, and every look goes through them all.
const FAR: f32 = 64.0;
/// From how far one who seeks someone notices whoever fits, whatever their signs.
const SOUGHT: f32 = 40.0;

/// Row, then column.
type Cell = (i32, i32);

struct Shown {
    state: EntityState,
    signs: Signs,
}

/// One entity that may be seen, if a ray says so.
struct Glimpse<'a> {
    sought: bool,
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
    /// Those who fit a description that is sought, whatever their signs. In the order of the descriptions, then of the
    /// cells.
    sought: Vec<((Description, Cell), Shown)>,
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

fn cell_of(position: Vec3) -> Cell {
    (along(position.y), along(position.x))
}

/// The entries of `sorted` in the cells within `reach` of `at`, and some that are farther. `key` is how a cell is
/// written in `sorted`.
fn within<K: Ord + Copy>(
    sorted: &[(K, Shown)],
    key: impl Fn(Cell) -> K,
    at: Vec3,
    reach: f32,
) -> impl Iterator<Item = &Shown> {
    let columns = (along(at.x - reach), along(at.x + reach));
    (along(at.y - reach)..=along(at.y + reach)).flat_map(move |row| {
        let (first, last) = (key((row, columns.0)), key((row, columns.1)));
        let start = sorted.partition_point(|(entry, _)| *entry < first);
        sorted[start..]
            .iter()
            .take_while(move |(entry, _)| *entry <= last)
            .map(|(_, shown)| shown)
    })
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
    /// `sought` is whom someone seeks in this tick, in order. Without any, no look is asked for.
    pub(crate) fn new(
        universe: &dyn Universe,
        states: &[EntityState],
        sought: &[Description],
    ) -> Self {
        let mut fitting = Vec::new();
        let mut near = Vec::new();
        let mut far = Vec::new();
        let mut reach: f32 = 0.0;
        for &state in states {
            let signs = universe.signs(&state);
            if !sought.is_empty() {
                let fits = Description {
                    kind: state.kind,
                    look: universe.look(&state),
                };
                if sought.binary_search(&fits).is_ok() {
                    let shown = Shown { state, signs };
                    fitting.push(((fits, cell_of(state.position)), shown));
                }
            }
            if !(signs.seen > 0.0 || signs.heard > 0.0) {
                continue;
            }
            let shown = Shown { state, signs };
            let range = signs.seen.max(signs.heard);
            if range > FAR {
                far.push(shown);
            } else {
                reach = reach.max(range);
                near.push((cell_of(state.position), shown));
            }
        }
        near.sort_by_key(|(cell, shown)| (*cell, shown.state.id));
        fitting.sort_by_key(|(key, shown)| (*key, shown.state.id));
        Self {
            near,
            far,
            reach,
            sought: fitting,
        }
    }

    /// Everything close enough to be noticed from `at` by its signs, and some that is not.
    fn around(&self, at: Vec3) -> impl Iterator<Item = &Shown> {
        within(&self.near, |cell| cell, at, self.reach).chain(&self.far)
    }

    /// Whether `state` is among those who fit.
    fn is_listed(&self, whom: Description, state: &EntityState) -> bool {
        let wanted = ((whom, cell_of(state.position)), state.id);
        self.sought
            .binary_search_by_key(&wanted, |(key, shown)| (*key, shown.state.id))
            .is_ok()
    }

    /// One look around by the entity `own`. Calls `notice` once for each entity that it notices.
    ///
    /// The rays go first to those that would not be noticed without one, nearest first. Whoever fits what it `seeks`
    /// comes before them, for all rays but [`RAYS_FOR_OTHERS`]. Of
    /// those that are only heard, it notices the clearest.
    pub(crate) fn look(
        &self,
        collisions: &dyn Collisions,
        body: Body,
        own: &EntityState,
        wary: bool,
        seeks: Option<Description>,
        notice: impl FnMut(&EntityState, Sense),
    ) {
        // Two versions of one look: most seek nothing, and pay nothing for those who do. With one version, a tick of
        // 5,000 fleeing characters took 17.2 ms instead of 16.1.
        if seeks.is_some() {
            self.glance::<true>(collisions, body, own, wary, seeks, notice);
        } else {
            self.glance::<false>(collisions, body, own, wary, seeks, notice);
        }
    }

    fn glance<'a, const SEEKING: bool>(
        &'a self,
        collisions: &dyn Collisions,
        body: Body,
        own: &EntityState,
        wary: bool,
        seeks: Option<Description>,
        mut notice: impl FnMut(&EntityState, Sense),
    ) {
        let (sin, cos) = own.heading.sin_cos();
        let mut glimpses: Vec<Glimpse> = Vec::new();
        // A share of how far each one carries, so that a loud noise far away beats a scream nearby.
        let mut voices = Voices::default();
        let mut consider = |shown: &'a Shown, listed: bool| {
            let other = &shown.state;
            if other.id == own.id {
                return;
            }
            let (east, north, up) = (
                other.position.x - own.position.x,
                other.position.y - own.position.y,
                other.position.z - own.position.z,
            );
            let distance = (east * east + north * north + up * up).sqrt();
            let sought =
                SEEKING && (listed || seeks.is_some_and(|whom| self.is_listed(whom, other)));
            // Those who fit and are close are all taken from their own list, and only from there.
            if listed != (sought && distance <= SOUGHT) {
                return;
            }
            // One without any signs may be here because it is sought. It is not even heard from no distance.
            let voice = (shown.signs.heard > 0.0 && distance <= shown.signs.heard)
                .then_some(distance / shown.signs.heard);
            if (listed || distance <= shown.signs.seen)
                && (wary || east * cos + north * sin >= WIDEST * east.hypot(north))
            {
                glimpses.push(Glimpse {
                    sought,
                    voice,
                    distance,
                    state: other,
                });
            } else if let Some(voice) = voice {
                voices.add(voice, other);
            }
        };
        if let Some(whom) = seeks {
            for shown in within(&self.sought, |cell| (whom, cell), own.position, SOUGHT) {
                consider(shown, true);
            }
        }
        for shown in self.around(own.position) {
            consider(shown, false);
        }
        // Only the ones that get a ray need to come first.
        let first = |a: &Glimpse, b: &Glimpse| {
            let by_fit = if SEEKING {
                b.sought.cmp(&a.sought)
            } else {
                Ordering::Equal
            };
            by_fit
                .then(a.voice.is_some().cmp(&b.voice.is_some()))
                .then(a.distance.total_cmp(&b.distance))
                .then(a.state.id.cmp(&b.state.id))
        };
        if glimpses.len() > RAYS {
            if SEEKING {
                glimpses.sort_unstable_by(first);
                let sought = glimpses.partition_point(|glimpse| glimpse.sought);
                let taken = sought.min(RAYS - RAYS_FOR_OTHERS);
                glimpses[taken..].rotate_left(sought - taken);
            } else {
                glimpses.select_nth_unstable_by(RAYS - 1, first);
            }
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
