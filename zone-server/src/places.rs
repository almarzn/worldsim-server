//! Where entities appear: the free places around the start of the zone, nearest first.

use std::collections::BTreeMap;

use worldsim_core::Vec3;

use crate::{Body, World, random::Random};

/// How far from the start an entity can appear, in meters.
const REACH: f32 = 100.0;
/// How far from where it fell a player gets up, in meters, if there is a place.
const FAR: f32 = 50.0;
/// How many places are tried for that.
const FAR_TRIES: usize = 256;
/// How many of them can be new ones: each can take a search for a way, about 0.1 ms.
const FAR_LOOKS: usize = 16;
/// What the random numbers are for.
const FAR_PLACE: u64 = 5 << 32;

#[derive(Clone, Copy)]
enum Spot {
    Untried,
    /// Nobody can appear there.
    Unusable,
    Free(Vec3),
}

pub(crate) struct Places {
    /// Offsets from the start on a square grid, nearest first.
    offsets: Vec<(i16, i16)>,
    start: Vec3,
    spacing: f32,
    /// What each offset is, in the same order.
    known: Vec<Spot>,
    /// The first place found. The others can be walked to from it.
    anchor: Option<Vec3>,
    random: Random,
}

impl Places {
    pub(crate) fn new(body: Body, start: Vec3) -> Self {
        let spacing = 2.0 * body.radius() + 0.1;
        let mut side: i16 = 0;
        while side < 500 && f32::from(side) * spacing < REACH {
            side += 1;
        }
        let square = |(east, north): (i16, i16)| {
            i32::from(east) * i32::from(east) + i32::from(north) * i32::from(north)
        };
        let mut offsets: Vec<(i16, i16)> = (-side..=side)
            .flat_map(|east| (-side..=side).map(move |north| (east, north)))
            .filter(|&offset| square(offset) <= square((side, 0)))
            .collect();
        offsets.sort_by_key(|&offset| (square(offset), offset));
        Self {
            known: vec![Spot::Untried; offsets.len()],
            offsets,
            start,
            spacing,
            anchor: None,
            random: Random::new(FAR_PLACE, 0),
        }
    }

    /// Entities appear around another place from now on.
    pub(crate) fn move_to(&mut self, start: Vec3) {
        if start != self.start {
            self.start = start;
            self.anchor = None;
            self.known.fill(Spot::Untried);
        }
    }

    /// A place picked at random, at least [`FAR`] from `fell` so that nobody gets up in front of whoever put it down. The
    /// farthest one tried if none is, and any free one if all those tried are taken.
    pub(crate) fn far_from(
        &mut self,
        fell: Vec3,
        world: &World,
        body: Body,
        taken: &mut Taken,
    ) -> Option<Vec3> {
        let count = self.offsets.len() as u64;
        let mut farthest: Option<(f32, Vec3)> = None;
        let mut looks = 0;
        for _ in 0..FAR_TRIES {
            #[expect(clippy::cast_possible_truncation, reason = "below the length")]
            let number = (self.random.next() % count) as usize;
            if let Spot::Untried = self.known[number] {
                if looks == FAR_LOOKS {
                    continue;
                }
                looks += 1;
            }
            if let Some(place) = self.place(number, world, body)
                && !taken.covers(place)
            {
                let away = (place.x - fell.x).hypot(place.y - fell.y);
                if away >= FAR {
                    return Some(place);
                }
                if farthest.is_none_or(|(most, _)| away > most) {
                    farthest = Some((away, place));
                }
            }
        }
        match farthest {
            Some((_, place)) => Some(place),
            None => self.free(world, body, taken),
        }
    }

    /// The nearest place that nobody stands on. `None` when all are taken.
    ///
    /// The search starts at `taken.searched`: the places before it were already found taken.
    pub(crate) fn free(&mut self, world: &World, body: Body, taken: &mut Taken) -> Option<Vec3> {
        for number in taken.searched..self.offsets.len() {
            taken.searched = number;
            if let Some(place) = self.place(number, world, body)
                && !taken.covers(place)
            {
                return Some(place);
            }
        }
        taken.searched = self.offsets.len();
        None
    }

    /// The place of this number, looked at once.
    fn place(&mut self, number: usize, world: &World, body: Body) -> Option<Vec3> {
        if let Spot::Untried = self.known[number] {
            let spot = self.look(world, body, self.offsets[number]);
            self.known[number] = spot.map_or(Spot::Unusable, Spot::Free);
        }
        match self.known[number] {
            Spot::Free(place) => Some(place),
            Spot::Untried | Spot::Unusable => None,
        }
    }

    /// The place at this offset, if the body fits there and can walk from the other places.
    fn look(&mut self, world: &World, body: Body, (east, north): (i16, i16)) -> Option<Vec3> {
        let start = self.start;
        let spot = Vec3::new(
            start.x + f32::from(east) * self.spacing,
            start.y + f32::from(north) * self.spacing,
            start.z,
        );
        let spot = body.fits(world.collisions.as_ref(), spot)?;
        let way = world.paths.path(self.anchor.unwrap_or(spot), spot).ok()?;
        let end = way.last()?;
        let there = (end.x - spot.x).hypot(end.y - spot.y) <= 2.0 * body.radius();
        there.then(|| {
            self.anchor.get_or_insert(spot);
            spot
        })
    }
}

/// Where entities stand, to find the ones near a place.
pub(crate) struct Taken {
    /// Two bodies closer than this overlap, and no cell is smaller.
    apart: f32,
    /// How many places, nearest first, are known to be of no use. Entities are only added.
    searched: usize,
    cells: BTreeMap<(i32, i32), Vec<Vec3>>,
}

impl Taken {
    pub(crate) fn new(body: Body, standing: impl Iterator<Item = Vec3>) -> Self {
        let mut taken = Self {
            apart: 2.0 * body.radius(),
            searched: 0,
            cells: BTreeMap::new(),
        };
        standing.for_each(|position| taken.add(position));
        taken
    }

    pub(crate) fn add(&mut self, position: Vec3) {
        let cell = self.cell(position);
        self.cells.entry(cell).or_default().push(position);
    }

    fn cell(&self, position: Vec3) -> (i32, i32) {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a map is a few kilometers wide"
        )]
        let along = |value: f32| (value / self.apart).floor() as i32;
        (along(position.x), along(position.y))
    }

    fn covers(&self, place: Vec3) -> bool {
        let (x, y) = self.cell(place);
        (x - 1..=x + 1)
            .flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y)))
            .filter_map(|cell| self.cells.get(&cell))
            .flatten()
            .any(|other| (other.x - place.x).hypot(other.y - place.y) < self.apart)
    }
}
