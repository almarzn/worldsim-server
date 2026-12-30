use std::{f32::consts::TAU, time::Duration};

use worldsim_core::Wish;

use crate::bench::{Act, Event, ReadError, Recording, random::Random};

/// A made-up crowd: players come over a while, walk around where they appeared, and some leave and come back.
#[derive(Clone, Copy, Debug)]
pub struct Pattern {
    pub players: u32,
    pub lasts: Duration,
    /// Everyone has come by then.
    pub arrive_within: Duration,
    /// How long a player stays, on average.
    pub stays: Duration,
    /// How far they go from where they appeared, in meters.
    pub radius: f32,
    /// How fast the whole crowd goes east, in meters per second.
    pub drift: f32,
    /// What a wish of length 1 gives, in meters per second.
    pub top_speed: f32,
    pub seed: u64,
}

impl Pattern {
    pub fn recording(&self) -> Result<Recording, ReadError> {
        let mut events = Vec::new();
        for player in 0..self.players {
            let mut random = Random(self.seed ^ (u64::from(player) << 32));
            let mut now = random.up_to(self.arrive_within);
            while now < self.lasts {
                // Few stay for very long, most leave before the average.
                let stays = self
                    .stays
                    .mul_f32(-(1.0 - random.share()).max(1e-4).ln())
                    .max(Duration::from_secs(1));
                let leaves = (now + stays).min(self.lasts);
                self.visit(player, now, leaves, &mut random, &mut events);
                now = leaves + Duration::from_secs(1) + random.up_to(Duration::from_secs(10));
            }
        }
        Recording::new(events)
    }

    fn visit(
        &self,
        player: u32,
        arrives: Duration,
        leaves: Duration,
        random: &mut Random,
        events: &mut Vec<Event>,
    ) {
        let mut push = |at, act| events.push(Event { at, player, act });
        push(arrives, Act::Arrives);
        // Where it would be with nothing in the way, from where it appeared.
        let (mut east, mut north) = (0.0_f32, 0.0_f32);
        let mut now = arrives;
        while now < leaves {
            if random.share() < 0.15 {
                push(now, Act::Wishes(Wish::STAY));
                now += Duration::from_secs(1) + random.up_to(Duration::from_secs(4));
                continue;
            }
            let angle = random.share() * TAU;
            let distance = random.share().sqrt() * self.radius;
            let (to_east, to_north) = (
                distance * angle.cos() + self.drift * now.as_secs_f32(),
                distance * angle.sin(),
            );
            let far = (to_east - east).hypot(to_north - north).max(0.1);
            let pace = 0.4 + 0.6 * random.share();
            let wish = Wish::new(
                (to_east - east) / far * pace,
                (to_north - north) / far * pace,
            );
            push(now, Act::Wishes(wish.unwrap_or(Wish::STAY)));
            now += Duration::from_secs_f32(far / (pace * self.top_speed).max(0.1));
            (east, north) = (to_east, to_north);
        }
        push(leaves, Act::Leaves);
    }
}

/// Players who move at a constant speed, back and forth on a straight line of `length` meters, each in its own
/// direction. `speeds` are in meters per second, `top_speed` at most. Someone who watches must see that same speed.
pub fn probes(
    speeds: &[f32],
    top_speed: f32,
    length: f32,
    lasts: Duration,
) -> Result<Recording, ReadError> {
    let mut events = Vec::new();
    for (player, &speed) in (0_u32..).zip(speeds) {
        let mut push = |at, act| events.push(Event { at, player, act });
        push(Duration::ZERO, Act::Arrives);
        // The golden angle: no two directions are the same.
        #[expect(clippy::cast_precision_loss, reason = "a few probes")]
        let angle = player as f32 * 2.399_963;
        let pace = speed / top_speed;
        let (east, north) = (angle.cos() * pace, angle.sin() * pace);
        let one_way = Duration::from_secs_f32(length / speed.max(0.1));
        let (mut now, mut way) = (Duration::ZERO, 1.0);
        while speed > 0.0 && now < lasts {
            let wish = Wish::new(east * way, north * way).unwrap_or(Wish::STAY);
            push(now, Act::Wishes(wish));
            now += one_way;
            way = -way;
        }
        push(lasts, Act::Leaves);
    }
    Recording::new(events)
}
