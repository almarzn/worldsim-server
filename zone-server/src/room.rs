//! How many characters fit around the players, and which ones make way.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::{EntityState, Places, TICKS_PER_SECOND, Vec3};
use worldsim_navigation::Collisions;

use crate::{Body, notice::EYES, random::Random};

/// The side of a square, in meters. What counts together is a square and the eight around it.
const SQUARE: f32 = 50.0;
/// Whoever makes way comes back once there is room for this share of the room beside it. Else a
/// player who walks to and fro would make the street flicker.
const SPARE: usize = 10;
/// In meters. A player that is this far or farther does not see anyone disappear.
const FAR: f32 = 100.0;
/// How many players are asked first whether they see a place: the nearest, who most often do.
const WITNESSES: usize = 32;
/// In meters. Out of sight, nobody disappears closer than this.
const HIDDEN: f32 = 20.0;
/// How many squares away from every player a character is out of reach: more than 300 m, which is as far as a player is
/// shown anyone.
const REACH: i32 = 6;
/// How long one has made way, in seconds, and how far from every player it may then disappear in
/// plain sight, in meters. The longer it takes, the less it matters who sees.
const PATIENCE: [(u64, f32); 2] = [(20, 50.0), (40, 20.0)];
/// The same when the players alone fill the room.
const IMPATIENCE: [(u64, f32); 3] = [(0, 50.0), (5, 20.0), (20, 0.0)];

type Square = (i32, i32);

fn square(at: Vec3) -> Square {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map is a few kilometers wide"
    )]
    let along = |value: f32| (value / SQUARE).floor() as i32;
    (along(at.x), along(at.y))
}

fn around(at: Vec3, reach: i32) -> impl Iterator<Item = Square> {
    let (x, y) = square(at);
    (-reach..=reach).flat_map(move |i| (-reach..=reach).map(move |j| (x + i, y + j)))
}

/// What a character does about the players around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Verdict {
    Stays,
    /// It walks away from these players.
    Leaves(Places),
    Disappears,
}

/// Who asks.
pub(crate) struct Asks {
    pub(crate) at: Vec3,
    /// For how many ticks it has made way, and has not been counted. `None` if it does not.
    pub(crate) leaving: Option<u64>,
    /// Seconds that it waits longer than others, so that a crowd does not go in one instant.
    pub(crate) lingers: u64,
    /// Whether it is busy with someone, such as whoever flees.
    pub(crate) busy: bool,
}

/// Who is where, counted once in a while.
pub(crate) struct Room {
    /// The most entities in a square and the eight around it. The players come first.
    most: usize,
    players: BTreeMap<Square, Vec<Vec3>>,
    characters: BTreeMap<Square, usize>,
    /// The squares within [`REACH`] of a player, at the last count.
    reached: BTreeSet<Square>,
}

impl Room {
    pub(crate) fn new(most: usize) -> Self {
        Self {
            most,
            players: BTreeMap::new(),
            characters: BTreeMap::new(),
            reached: BTreeSet::new(),
        }
    }

    /// Whose eyes to stay out of: at every tick, since players move.
    pub(crate) fn see<'a>(&mut self, players: impl Iterator<Item = &'a EntityState>) {
        self.players.clear();
        for player in players {
            let at = player.position;
            self.players.entry(square(at)).or_default().push(at);
        }
    }

    /// Counts again those that do not make way.
    pub(crate) fn count(&mut self, characters: impl Iterator<Item = Vec3>) {
        self.characters.clear();
        characters.for_each(|at| self.add(at));
        self.reached = self
            .players
            .values()
            .filter_map(|there| there.first())
            .flat_map(|&at| around(at, REACH))
            .collect();
    }

    /// Whether there is no player at all, so that nobody sees anyone.
    pub(crate) fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    /// Whether it is of use elsewhere: there are players, and none within [`REACH`].
    pub(crate) fn is_out_of_reach(&self, at: Vec3) -> bool {
        // The last count may miss a player who has just come.
        !self.reached.is_empty()
            && !self.reached.contains(&square(at))
            && self.watchers(at).next().is_none()
    }

    /// A player around whom to appear. Each square with players has the same chance, so that a crowd does not take
    /// every character from the few who are elsewhere.
    pub(crate) fn someone(&self, random: &mut Random) -> Option<Vec3> {
        let there = self
            .players
            .values()
            .nth(random.below(self.players.len())?)?;
        there.get(random.below(there.len())?).copied()
    }

    pub(crate) fn add(&mut self, at: Vec3) {
        *self.characters.entry(square(at)).or_default() += 1;
    }

    fn remove(&mut self, at: Vec3) {
        if let Some(count) = self.characters.get_mut(&square(at)) {
            *count = count.saturating_sub(1);
        }
    }

    /// How many characters fit around `at`, or `None` if there is no player to see them.
    fn fit(&self, at: Vec3) -> Option<usize> {
        let players: usize = around(at, 1)
            .filter_map(|square| self.players.get(&square))
            .map(Vec::len)
            .sum();
        (players > 0).then(|| self.most.saturating_sub(players))
    }

    fn here(&self, at: Vec3) -> usize {
        around(at, 1)
            .filter_map(|square| self.characters.get(&square))
            .sum()
    }

    /// The players less than [`FAR`] from a place, with their distance.
    fn watchers(&self, at: Vec3) -> impl Iterator<Item = (f32, Vec3)> {
        around(at, 2)
            .filter_map(|square| self.players.get(&square))
            .flatten()
            .map(move |&player| ((player.x - at.x).hypot(player.y - at.y), player))
            .filter(|&(distance, _)| distance < FAR)
    }

    fn near(&self, at: Vec3) -> Near {
        let mut near = Near(Vec::with_capacity(WITNESSES + 1));
        for (distance, player) in self.watchers(at) {
            let rank = near.0.partition_point(|&(other, _)| other <= distance);
            if rank < WITNESSES {
                near.0.insert(rank, (distance, player));
                near.0.truncate(WITNESSES);
            }
        }
        near
    }

    /// Whether no player can see a body at `at`, nor is about to.
    fn misses(&self, near: &Near, collisions: &dyn Collisions, body: Body, at: Vec3) -> bool {
        // Head to head: a low wall hides nobody.
        let head = |feet: Vec3| Vec3::new(feet.x, feet.y, feet.z + body.height() * EYES);
        let hidden =
            |(_, player): (f32, Vec3)| collisions.first_hit(head(player), head(at)).is_some();
        near.closest() >= HIDDEN
            && near.0.iter().copied().all(hidden)
            && (near.0.len() < WITNESSES || self.watchers(at).all(hidden))
    }

    /// Whether a character can appear at `at`: out of sight, and with room to spare.
    /// The longer the character has waited to come, in ticks, the less it matters who sees.
    pub(crate) fn welcomes(
        &self,
        collisions: &dyn Collisions,
        body: Body,
        at: Vec3,
        waited: u64,
    ) -> bool {
        let spare = self.most / SPARE;
        self.fit(at).is_none_or(|fit| self.here(at) + spare < fit) && {
            let near = self.near(at);
            near.lets(&PATIENCE, waited / TICKS_PER_SECOND)
                || self.misses(&near, collisions, body, at)
        }
    }

    /// Decides for one character, and counts the others as if it had done so already.
    pub(crate) fn judge(
        &mut self,
        collisions: &dyn Collisions,
        body: Body,
        asks: &Asks,
    ) -> Verdict {
        let &Asks {
            at,
            leaving,
            lingers,
            busy,
        } = asks;
        let here = self.here(at);
        let fit = self.fit(at);
        let crowded = fit == Some(0);
        let enough = match (fit, leaving) {
            (None, _) => true,
            (Some(fit), Some(_)) => here + self.most / SPARE < fit,
            (Some(fit), None) => here <= fit,
        };
        if enough || busy && !crowded {
            if leaving.is_some() {
                self.add(at);
            }
            return Verdict::Stays;
        }
        if leaving.is_none() {
            self.remove(at);
        }
        let near = self.near(at);
        let waited = (leaving.unwrap_or(0) / TICKS_PER_SECOND).saturating_sub(lingers);
        let goes = if crowded {
            near.lets(&IMPATIENCE, waited)
        } else {
            near.lets(&PATIENCE, waited) || self.misses(&near, collisions, body, at)
        };
        if goes {
            return Verdict::Disappears;
        }
        Verdict::Leaves(near.0.iter().map(|&(_, player)| player).collect())
    }
}

/// The distance and place of the [`WITNESSES`] nearest players, less than [`FAR`] away.
///
/// The nearest comes first.
struct Near(Vec<(f32, Vec3)>);

impl Near {
    fn closest(&self) -> f32 {
        self.0.first().map_or(f32::INFINITY, |&(far, _)| far)
    }

    /// Whether one may come or go in plain sight after this many seconds.
    fn lets(&self, steps: &[(u64, f32)], waited: u64) -> bool {
        steps
            .iter()
            .any(|&(seconds, far)| waited >= seconds && self.closest() >= far)
    }
}
