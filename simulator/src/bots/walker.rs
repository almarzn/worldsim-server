//! Where a bot wants to go.

use std::time::Duration;

use worldsim_core::Wish;

/// A goal this near is reached.
const REACHED: f32 = 1.5;
/// A bot that has moved less than [`MOVED`] in this time is against something.
const STUCK_AFTER: Duration = Duration::from_secs(2);
const MOVED: f32 = 0.5;

/// Walks to random places around where it appeared, and changes its mind now and then.
///
/// Its choices depend on its seed alone: the n-th one is the same in every run.
#[derive(Debug)]
pub struct Walker {
    random: u64,
    radius: f32,
    home: Option<(f32, f32)>,
    plan: Option<Plan>,
    /// Where it was, and since when it has not gone [`MOVED`] from there.
    anchor: ((f32, f32), Duration),
}

#[derive(Clone, Copy, Debug)]
struct Plan {
    /// From home. `None` to stand for a while.
    goal: Option<(f32, f32)>,
    pace: f32,
    until: Duration,
}

impl Walker {
    /// Stays within `radius` meters of its first position.
    pub fn new(seed: u64, radius: f32) -> Self {
        Self {
            random: seed,
            radius,
            home: None,
            plan: None,
            anchor: ((0.0, 0.0), Duration::ZERO),
        }
    }

    /// The wish of a bot at `position`. It stays until it knows where it is.
    pub fn wish(&mut self, now: Duration, position: Option<(f32, f32)>) -> Wish {
        let Some((x, y)) = position else {
            return Wish::STAY;
        };
        let home = *self.home.get_or_insert((x, y));
        let (anchored, _) = self.anchor;
        if (x - anchored.0).hypot(y - anchored.1) > MOVED {
            self.anchor = ((x, y), now);
        }
        let stuck = now.saturating_sub(self.anchor.1) > STUCK_AFTER;
        let over = self.plan.is_none_or(|plan| {
            now >= plan.until
                || plan.goal.is_some_and(|(east, north)| {
                    stuck || (home.0 + east - x).hypot(home.1 + north - y) < REACHED
                })
        });
        let plan = match self.plan {
            Some(plan) if !over => plan,
            _ => {
                let plan = self.decide(now);
                self.anchor = ((x, y), now);
                self.plan = Some(plan);
                plan
            }
        };
        let Some((east, north)) = plan.goal else {
            return Wish::STAY;
        };
        let (east, north) = (home.0 + east - x, home.1 + north - y);
        let far = east.hypot(north).max(f32::EPSILON);
        Wish::new(east / far * plan.pace, north / far * plan.pace).unwrap_or(Wish::STAY)
    }

    fn decide(&mut self, now: Duration) -> Plan {
        let stands = self.share() < 0.15;
        let angle = self.share() * std::f32::consts::TAU;
        // The root spreads the goals evenly over the disc.
        let distance = self.share().sqrt() * self.radius;
        let pace = 0.4 + 0.6 * self.share();
        let seconds = if stands {
            1.0 + 4.0 * self.share()
        } else {
            4.0 + 26.0 * self.share()
        };
        Plan {
            goal: (!stands).then(|| (distance * angle.cos(), distance * angle.sin())),
            pace,
            until: now + Duration::from_secs_f32(seconds),
        }
    }

    /// From 0 to 1, by `SplitMix64`.
    fn share(&mut self) -> f32 {
        self.random = self.random.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.random;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let [.., low, high] = (mixed ^ (mixed >> 31)).to_le_bytes();
        f32::from(u16::from_le_bytes([low, high])) / f32::from(u16::MAX)
    }
}
