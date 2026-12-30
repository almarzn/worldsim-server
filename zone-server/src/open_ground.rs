//! Flat ground without an end, where only players walk.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::{
    EntityId, EntityState, Errand, Health, KindId, Lean, Record, ShotNumber, StanceId,
    TICKS_PER_SECOND, Tick, Universe, Vec3, Wish, ZoneId,
};

use crate::{
    Area, Blow, Body, Controlled, Drives, Input, Kernel, LetGo, OnLane, Passer, Push, RideRecord,
    Said, Taken, Traveller, Walker, Wanted,
    simulation::{LEAVES_AFTER, REMEMBERED, STOPS_AFTER},
};

/// Nothing is in anybody's way, nobody fires and nothing rides. It is simple enough to check who controls what in
/// [`crate::Simulation`] against it.
pub struct OpenGround {
    top_speed: f32,
    start: Vec3,
    loaded: Tick,
    tick: Tick,
    players: BTreeMap<EntityId, Player>,
    /// The first tick without each of those that left.
    left: BTreeMap<EntityId, Tick>,
    just_left: Vec<(EntityId, Traveller)>,
}

struct Player {
    state: EntityState,
    wish: Wish,
    controlled: Controlled,
    heard: Tick,
    loaded: Tick,
}

impl OpenGround {
    /// Everyone appears at `start`.
    pub fn new(body: Body, start: Vec3, loaded: Tick) -> Self {
        Self {
            top_speed: body.top_speed(),
            start,
            loaded,
            tick: loaded,
            players: BTreeMap::new(),
            left: BTreeMap::new(),
            just_left: Vec::new(),
        }
    }

    fn comes_in(&self, input: &Input) -> Player {
        Player {
            state: standing(input.entity, self.start),
            wish: input.wish,
            controlled: taken(input, ShotNumber::default()),
            heard: self.tick,
            loaded: self.loaded,
        }
    }
}

fn standing(id: EntityId, position: Vec3) -> EntityState {
    EntityState {
        id,
        kind: KindId::default(),
        stance: StanceId::default(),
        health: Health::FULL,
        position,
        velocity: Vec3::default(),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    }
}

/// Every shot is answered, and none is fired.
fn taken(input: &Input, answered: ShotNumber) -> Controlled {
    let last = input.shots.as_slice().last().map(|shot| shot.number);
    Controlled {
        connection: input.connection,
        sequence: input.sequence,
        shot: last.map_or(answered, |last| last.max(answered)),
        placed: None,
    }
}

impl Player {
    /// Nobody is ever hurt or fires here.
    fn traveller(&self) -> Traveller {
        Traveller {
            position: self.state.position,
            velocity: self.state.velocity,
            heading: self.state.heading,
            wish: self.wish,
            connection: self.controlled.connection,
            sequence: self.controlled.sequence,
            loaded: self.loaded,
            heard: self.heard,
            health: Health::FULL,
            out_since: None,
            up_since: self.loaded,
            answered: self.controlled.shot,
            waiting: Vec::new(),
            fired: None,
            asleep_since: None,
            taken: Taken::default(),
        }
    }

    fn walk(&mut self, now: Tick, top_speed: f32) {
        if now.0 - self.heard.0 >= STOPS_AFTER {
            self.wish = Wish::STAY;
        }
        let (east, north) = (self.wish.east(), self.wish.north());
        if east != 0.0 || north != 0.0 {
            self.state.heading = north.atan2(east);
        }
        self.state.velocity = Vec3::new(east * top_speed, north * top_speed, 0.0);
        #[expect(clippy::cast_precision_loss, reason = "20 is exact")]
        let per_second = TICKS_PER_SECOND as f32;
        self.state.position.x += self.state.velocity.x / per_second;
        self.state.position.y += self.state.velocity.y / per_second;
    }
}

impl Kernel for OpenGround {
    fn step(&mut self, now: Tick, inputs: &[Input]) {
        self.tick = now.max(Tick(self.tick.0 + 1));
        let tick = self.tick;
        let mut new: BTreeMap<EntityId, Input> = BTreeMap::new();
        for input in inputs {
            if let Some(player) = self.players.get_mut(&input.entity) {
                let last = (player.controlled.connection, player.controlled.sequence);
                if input.seen >= player.loaded && input.number() > last {
                    player.wish = input.wish;
                    player.controlled = taken(input, player.controlled.shot);
                    player.heard = tick;
                }
                continue;
            }
            let gone = self.left.get(&input.entity);
            if input.seen >= self.loaded && gone.is_none_or(|&since| input.seen >= since) {
                let first = new.entry(input.entity).or_insert(*input);
                if input.number() > first.number() {
                    *first = *input;
                }
            }
        }
        let left = &mut self.left;
        let just_left = &mut self.just_left;
        just_left.clear();
        self.players.retain(|&id, player| {
            let stays = tick.0 - player.heard.0 < LEAVES_AFTER;
            if !stays {
                left.insert(id, tick);
                just_left.push((id, player.traveller()));
            }
            stays
        });
        left.retain(|_, since| tick.0 - since.0 < REMEMBERED);
        for player in self.players.values_mut() {
            player.walk(tick, self.top_speed);
        }
        for (id, input) in new {
            let player = self.comes_in(&input);
            self.players.insert(id, player);
        }
    }

    fn tick(&self) -> Tick {
        self.tick
    }

    fn walkers(&self) -> impl ExactSizeIterator<Item = Walker> + '_ {
        self.players.values().map(|player| Walker {
            state: player.state,
            controlled: Some(player.controlled),
        })
    }

    fn redraw(&mut self, area: Area) {
        self.start = area.start.unwrap_or(self.start);
    }

    fn universe(&self) -> Option<&dyn Universe> {
        None
    }

    fn has_character(&self, _: EntityId) -> bool {
        false
    }

    fn ask(&mut self, _: EntityId, _: &Errand) -> bool {
        false
    }

    fn take_words(&mut self) -> Vec<Said> {
        Vec::new()
    }

    fn has_player(&self, player: EntityId) -> bool {
        self.players.contains_key(&player)
    }

    fn traveller(&self, player: EntityId) -> Option<Traveller> {
        self.players.get(&player).map(Player::traveller)
    }

    fn release(&mut self, player: EntityId) -> Option<(Traveller, Option<Drives>)> {
        let player = self.players.remove(&player)?;
        Some((player.traveller(), None))
    }

    /// No character lives here.
    fn let_go(&mut self, _: EntityId) -> Option<Passer> {
        None
    }

    fn take_in(&mut self, _: EntityId, _: Passer) {}

    fn has_in_traffic(&self, _: EntityId) -> bool {
        false
    }

    fn lane_zones(&self) -> Vec<ZoneId> {
        Vec::new()
    }

    fn unsettled_lanes(&self) -> Vec<ZoneId> {
        Vec::new()
    }

    fn settle_lanes(&mut self) {}

    fn show_lanes(&self) -> Vec<(EntityId, OnLane)> {
        Vec::new()
    }

    fn behind_on_lane(&self, _: &OnLane) -> Option<ZoneId> {
        None
    }

    fn owner_on_lane(&self, _: &OnLane) -> Option<ZoneId> {
        None
    }

    fn see_lanes(&mut self, _: &BTreeSet<ZoneId>, _: Vec<(EntityId, OnLane)>) {}

    fn leave_lanes(&mut self) -> Vec<(EntityId, LetGo)> {
        Vec::new()
    }

    fn take_ride_in(&mut self, _: EntityId, _: &Record) {}

    fn used_rides(&self) -> Vec<EntityId> {
        Vec::new()
    }

    fn ride(&self, _: EntityId) -> Option<RideRecord> {
        None
    }

    fn strays(&self) -> Vec<EntityId> {
        Vec::new()
    }

    fn part(&mut self, _: EntityId) -> Option<RideRecord> {
        None
    }

    fn stand(&mut self, _: EntityId, _: &RideRecord, _: bool) -> bool {
        false
    }

    fn remove(&mut self, entity: EntityId) {
        self.players.remove(&entity);
    }

    fn wants(&self, _: EntityId) -> Option<Wanted> {
        None
    }

    /// Nobody drives here.
    fn admit(&mut self, player: EntityId, traveller: Traveller, _: Option<Drives>) {
        self.left.remove(&player);
        let state = EntityState {
            position: traveller.position,
            velocity: traveller.velocity,
            heading: traveller.heading,
            ..standing(player, self.start)
        };
        let player_of_it = Player {
            state,
            wish: traveller.wish,
            controlled: Controlled {
                connection: traveller.connection,
                sequence: traveller.sequence,
                shot: traveller.answered,
                placed: None,
            },
            heard: traveller.heard,
            loaded: traveller.loaded,
        };
        self.players.insert(player, player_of_it);
    }

    fn take_left(&mut self) -> Vec<(EntityId, Traveller)> {
        std::mem::take(&mut self.just_left)
    }

    fn show(&mut self, _: Tick, _: &[EntityState]) {}

    fn take_blows(&mut self) -> Vec<Blow> {
        Vec::new()
    }

    fn hurt(&mut self, _: Blow) {}

    fn take_pushes(&mut self) -> Vec<Push> {
        Vec::new()
    }

    fn push(&mut self, _: Push) -> bool {
        false
    }

    fn answered(&mut self, _: &Push, _: Tick) {}
}
