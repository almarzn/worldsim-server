//! Flat ground without an end, where only players walk.

use std::collections::BTreeMap;

use worldsim_core::{
    EntityId, EntityState, Errand, Health, KindId, Lean, ShotNumber, StanceId, TICKS_PER_SECOND,
    Tick, Universe, Vec3, Wish,
};

use crate::{
    Body, Controlled, Input, Kernel, Said, Walker,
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
}

struct Player {
    state: EntityState,
    wish: Wish,
    controlled: Controlled,
    heard: Tick,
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
        }
    }

    fn comes_in(&self, input: &Input) -> Player {
        Player {
            state: EntityState {
                id: input.entity,
                kind: KindId::default(),
                stance: StanceId::default(),
                health: Health::FULL,
                position: self.start,
                velocity: Vec3::default(),
                heading: 0.0,
                lean: Lean::default(),
                aboard: None,
            },
            wish: input.wish,
            controlled: taken(input, ShotNumber::default()),
            heard: self.tick,
        }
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
        for input in inputs.iter().filter(|input| input.seen >= self.loaded) {
            if let Some(player) = self.players.get_mut(&input.entity) {
                let last = (player.controlled.connection, player.controlled.sequence);
                if input.number() > last {
                    player.wish = input.wish;
                    player.controlled = taken(input, player.controlled.shot);
                    player.heard = tick;
                }
                continue;
            }
            let gone = self.left.get(&input.entity);
            if gone.is_none_or(|&since| input.seen >= since) {
                let first = new.entry(input.entity).or_insert(*input);
                if input.number() > first.number() {
                    *first = *input;
                }
            }
        }
        let left = &mut self.left;
        self.players.retain(|&id, player| {
            let stays = tick.0 - player.heard.0 < LEAVES_AFTER;
            if !stays {
                left.insert(id, tick);
            }
            stays
        });
        left.retain(|_, since| tick.0 - since.0 < REMEMBERED);
        for player in self.players.values_mut() {
            player.walk(tick, self.top_speed);
        }
        for (id, input) in new {
            self.left.remove(&id);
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
}
