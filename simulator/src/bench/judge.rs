use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    time::Duration,
};

use worldsim_core::EntityId;

use crate::bench::{Spread, Truth, screen::milliseconds, truth::Place};

/// A picture is judged this long after it was drawn: what really happened then is known by now.
const JUDGED_AFTER: Duration = Duration::from_secs(1);
/// Below this, an entity counts as standing, in meters per second.
const STANDS: f64 = 0.2;
/// An entity that covers less than this part of its way does not move on screen.
const FROZEN_BELOW: f64 = 0.1;
/// Up to this much further than its real speed allows, an entity looks uneven, which is jitter, but it does not jump.
const UNEVEN: f64 = 0.5;
/// A freeze shorter than this is only jitter.
const SHORTEST_FREEZE: Duration = Duration::from_millis(100);
/// Someone this near, in meters, has to stay on screen. Far below what a gateway shows, in all but the largest crowds.
const NEAR: f64 = 50.0;

/// How fast an entity really goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pace {
    Standing,
    /// Up to 10 m/s.
    Slow,
    /// Up to 50 m/s.
    Fast,
    /// Above 50 m/s, as a projectile.
    VeryFast,
}

impl Pace {
    fn of(speed: f64) -> Self {
        match speed {
            ..STANDS => Self::Standing,
            ..10.0 => Self::Slow,
            ..50.0 => Self::Fast,
            _ => Self::VeryFast,
        }
    }
}

/// What must hold for a run to pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// A jump of at least this many meters can be seen, and is counted.
    pub visible: f64,
    /// 99% of the pictures jump by less, in meters.
    pub jump_p99: f64,
    /// Visible jumps for each entity on screen and each minute.
    pub jumps_per_minute: f64,
    /// No entity stands still on screen for longer while it moves in the world, in seconds.
    pub freeze: f64,
    /// No watcher goes without a newer state for longer, in seconds.
    pub silence: f64,
    /// No input of a watcher takes longer to count, in seconds.
    pub answer: f64,
    /// Out of 100 who are near a watcher, how many may be missing from its screen.
    pub missing: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            visible: 0.25,
            jump_p99: 0.05,
            jumps_per_minute: 1.0,
            freeze: 0.3,
            silence: 0.5,
            answer: 0.5,
            missing: 1.0,
        }
    }
}

/// One entity in one picture.
#[derive(Clone, Copy, Debug)]
struct Shown {
    now: Duration,
    /// The time of the world in the picture.
    at: f64,
    position: [f64; 2],
}

#[derive(Debug)]
struct Picture {
    watcher: EntityId,
    now: Duration,
    at: f64,
    entities: Vec<(EntityId, [f64; 2])>,
}

/// In the order in which it happened.
#[derive(Debug)]
enum Waiting {
    Picture(Picture),
    Left { watcher: EntityId, now: Duration },
}

impl Waiting {
    fn since(&self) -> Duration {
        match self {
            Self::Picture(picture) => picture.now,
            Self::Left { now, .. } => *now,
        }
    }
}

/// What the entities of one pace looked like.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Movement {
    /// For how long entities were on screen, added up, in seconds.
    pub watched: f64,
    /// How much further an entity went from one picture to the next than its real speed allows, in meters. 0 up to
    /// half as far again: that is jitter.
    pub jump: Spread,
    /// Those that can be seen.
    pub jumps: u64,
    /// From where the server had the entity at the time of the picture, in meters.
    pub error: Spread,
    /// How far the velocity on screen is from the real one, in meters per second. Without the visible jumps and the
    /// pictures where the entity does not move: this is the jitter that the eye sees.
    pub jitter: Spread,
    /// How long an entity that moves stood still on screen, in seconds.
    pub freezes: Spread,
}

impl Movement {
    pub fn jumps_per_minute(&self) -> f64 {
        per_minute(self.jumps, self.watched)
    }

    fn merge(&mut self, other: &Self) {
        self.watched += other.watched;
        self.jump.merge(&other.jump);
        self.jumps += other.jumps;
        self.error.merge(&other.error);
        self.jitter.merge(&other.jitter);
        self.freezes.merge(&other.freezes);
    }
}

fn per_minute(count: u64, seconds: f64) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a figure to read")]
    let count = count as f64;
    if seconds > 0.0 {
        count * 60.0 / seconds
    } else {
        0.0
    }
}

/// What the watchers saw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub movements: BTreeMap<Pace, Movement>,
    /// How old the world on screen is, in milliseconds.
    pub delay: Spread,
    /// How far the time between two states is from the time between their ticks, in milliseconds.
    pub arrival_jitter: Spread,
    /// How long a watcher went without a newer state, in milliseconds. A world that stops shows here, and only here:
    /// nothing is known about where anyone should have been.
    pub silence: Spread,
    /// From when a watcher sends an input until it hears that the input counted, in milliseconds. The lag that a player
    /// feels in its own character.
    pub answers: Spread,
    /// Someone near who left the screen, but not the world.
    pub vanished: u64,
    /// Those who were near a watcher, counted once per second.
    pub near: u64,
    /// Out of [`near`](Self::near), those who were not on its screen.
    pub missing: u64,
    /// Entities in a picture that were not judged: nothing is known about them at that time, or the server itself put
    /// them elsewhere.
    pub unjudged: u64,
}

impl Report {
    pub fn merge(&mut self, other: &Self) {
        for (pace, movement) in &other.movements {
            self.movements.entry(*pace).or_default().merge(movement);
        }
        self.delay.merge(&other.delay);
        self.arrival_jitter.merge(&other.arrival_jitter);
        self.silence.merge(&other.silence);
        self.answers.merge(&other.answers);
        self.vanished += other.vanished;
        self.near += other.near;
        self.missing += other.missing;
        self.unjudged += other.unjudged;
    }

    /// Out of 100 who are near a watcher, how many are missing from its screen.
    pub fn missing(&self) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "a figure to read")]
        let (missing, near) = (self.missing as f64, self.near.max(1) as f64);
        missing * 100.0 / near
    }

    /// Whether everything stays within `limits`. A report where nothing moved proves nothing, so it does not pass.
    pub fn passes(&self, limits: &Limits) -> bool {
        let moved = self.movements.keys().any(|pace| *pace != Pace::Standing);
        moved
            && self.silence.most() <= limits.silence * 1000.0
            && self.answers.most() <= limits.answer * 1000.0
            && self.missing() <= limits.missing
            && self.movements.values().all(|movement| {
                movement.jump.percentile(99) <= limits.jump_p99
                    && movement.freezes.most() <= limits.freeze
                    && movement.jumps_per_minute() <= limits.jumps_per_minute
            })
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "  states arrive off beat by 50% {:.0} ms, 95% {:.0} ms, 99% {:.0} ms, max {:.0} ms",
            self.arrival_jitter.percentile(50),
            self.arrival_jitter.percentile(95),
            self.arrival_jitter.percentile(99),
            self.arrival_jitter.most(),
        )?;
        writeln!(
            f,
            "  world on screen is old by 50% {:.0} ms, 95% {:.0} ms, 99% {:.0} ms, max {:.0} ms",
            self.delay.percentile(50),
            self.delay.percentile(95),
            self.delay.percentile(99),
            self.delay.most(),
        )?;
        writeln!(
            f,
            "  an input counts after 50% {:.0} ms, 95% {:.0} ms, 99% {:.0} ms, max {:.0} ms",
            self.answers.percentile(50),
            self.answers.percentile(95),
            self.answers.percentile(99),
            self.answers.most(),
        )?;
        writeln!(
            f,
            "  longest time without a state {:.0} ms, {:.2}% of those nearby missing, {} vanished, {} not judged",
            self.silence.most(),
            self.missing(),
            self.vanished,
            self.unjudged
        )?;
        writeln!(
            f,
            "  {:<9} {:>9}  {:>23}  {:>9}  {:>15}  {:>15}  {:>20}",
            "",
            "watched",
            "jump p50/p99/max m",
            "seen/min",
            "error p99/max m",
            "jitter p50/p99",
            "freezes, p95/max s"
        )?;
        for (pace, movement) in &self.movements {
            writeln!(
                f,
                "  {:<9} {:>7.0} s  {:>7.3}/{:>7.3}/{:>7.2}  {:>9.2}  {:>7.3}/{:>7.2}  {:>6.2}/{:>4.2} m/s  {:>8}, {:>5.2}/{:>4.2}",
                format!("{pace:?}"),
                movement.watched,
                movement.jump.percentile(50),
                movement.jump.percentile(99),
                movement.jump.most(),
                movement.jumps_per_minute(),
                movement.error.percentile(99),
                movement.error.most(),
                movement.jitter.percentile(50),
                movement.jitter.percentile(99),
                movement.freezes.count(),
                movement.freezes.percentile(95),
                movement.freezes.most(),
            )?;
        }
        Ok(())
    }
}

/// The last picture of an entity, and what is needed to judge the next one.
#[derive(Clone, Copy, Debug)]
struct Track {
    last: Shown,
    /// For how long it has not moved on screen, while it does in the world.
    frozen: Duration,
    pace: Pace,
}

/// Looks at the pictures of the simulated players, and compares them with what the server had.
#[derive(Debug)]
pub struct Judge {
    visible: f64,
    waiting: VecDeque<Waiting>,
    /// By watcher.
    tracks: BTreeMap<EntityId, BTreeMap<EntityId, Track>>,
    /// The newest state of each watcher: its tick, in milliseconds, and when it came.
    states: BTreeMap<EntityId, (f64, Duration)>,
    /// The second in which each watcher last looked for who is missing.
    looked: BTreeMap<EntityId, u64>,
    report: Report,
}

impl Judge {
    /// `visible` is that of [`Limits`].
    pub fn new(visible: f64) -> Self {
        Self {
            visible,
            waiting: VecDeque::new(),
            tracks: BTreeMap::new(),
            states: BTreeMap::new(),
            looked: BTreeMap::new(),
            report: Report::default(),
        }
    }

    /// The watcher has a state of a newer tick, whose time is `at`.
    pub fn state(&mut self, now: Duration, watcher: EntityId, at: f64) {
        if let Some((before, came)) = self.states.insert(watcher, (at, now)) {
            let silence = milliseconds(now.saturating_sub(came));
            self.report.silence.add(silence);
            let off = silence - (at - before);
            self.report.arrival_jitter.add(off.abs());
        }
    }

    /// A watcher has heard that one of its inputs counted, after so long.
    pub fn answer(&mut self, after: Duration) {
        self.report.answers.add(milliseconds(after));
    }

    /// What is on the screen of `watcher` now. `now` counts from the same instant as the ticks.
    pub fn picture(
        &mut self,
        now: Duration,
        watcher: EntityId,
        at: f64,
        entities: Vec<(EntityId, [f64; 2])>,
    ) {
        self.waiting.push_back(Waiting::Picture(Picture {
            watcher,
            now,
            at,
            entities,
        }));
    }

    /// The watcher left. Its next picture is not compared with the last one.
    pub fn leave(&mut self, now: Duration, watcher: EntityId) {
        if let Some((_, came)) = self.states.remove(&watcher) {
            self.report
                .silence
                .add(milliseconds(now.saturating_sub(came)));
        }
        self.waiting.push_back(Waiting::Left { watcher, now });
    }

    /// Judges the pictures that are old enough. Call it before the truth forgets them.
    pub fn settle(&mut self, now: Duration, truth: &Truth) {
        while let Some(first) = self.waiting.pop_front() {
            if first.since() + JUDGED_AFTER > now {
                self.waiting.push_front(first);
                break;
            }
            self.take(first, truth);
        }
    }

    /// Judges what is left. `truth` has to go as far as the last picture.
    pub fn report(mut self, truth: &Truth) -> Report {
        while let Some(first) = self.waiting.pop_front() {
            self.take(first, truth);
        }
        for track in self.tracks.values().flat_map(BTreeMap::values) {
            end_freeze(&mut self.report, track);
        }
        self.report
    }

    fn take(&mut self, waiting: Waiting, truth: &Truth) {
        match waiting {
            Waiting::Picture(picture) => self.judge(picture, truth),
            Waiting::Left { watcher, .. } => {
                self.looked.remove(&watcher);
                for track in self.tracks.remove(&watcher).unwrap_or_default().values() {
                    end_freeze(&mut self.report, track);
                }
            }
        }
    }

    fn judge(&mut self, picture: Picture, truth: &Truth) {
        self.look_around(&picture, truth);
        let Picture {
            watcher,
            now,
            at,
            entities,
        } = picture;
        self.report.delay.add(milliseconds(now) - at);
        let mut before = self.tracks.remove(&watcher).unwrap_or_default();
        let mut tracks = BTreeMap::new();
        for (entity, position) in entities {
            let last = before.remove(&entity);
            let shown = Shown { now, at, position };
            // Where it is now, and where it was in the last picture.
            let place = truth.place(entity, at);
            let before = last.and_then(|track| Some((track, truth.place(entity, track.last.at)?)));
            let Some(place) = place else {
                self.report.unjudged += 1;
                if let Some(track) = last {
                    end_freeze(&mut self.report, &track);
                }
                continue;
            };
            let track = match before {
                Some((track, before)) => self.step(track, shown, place, before),
                None => Track {
                    last: shown,
                    frozen: Duration::ZERO,
                    pace: Pace::of(place.speed),
                },
            };
            tracks.insert(entity, track);
        }
        // Whoever is left in `before` is no longer on screen.
        let own = truth.place(watcher, at);
        for (entity, track) in before {
            end_freeze(&mut self.report, &track);
            let near = own
                .zip(truth.place(entity, at))
                .is_some_and(|(own, other)| distance(own.position, other.position) < NEAR);
            self.report.vanished += u64::from(near);
        }
        self.tracks.insert(watcher, tracks);
    }

    /// How many of those who are near the watcher are missing from its picture. Once per second.
    fn look_around(&mut self, picture: &Picture, truth: &Truth) {
        let second = picture.now.as_secs();
        // The first time, the watcher has only just arrived.
        let Some(looked) = self.looked.insert(picture.watcher, second) else {
            return;
        };
        let Some(own) = truth.place(picture.watcher, picture.at) else {
            return;
        };
        if looked == second {
            return;
        }
        for entity in truth.entities().filter(|&other| other != picture.watcher) {
            let here = truth.place(entity, picture.at);
            // Someone who has just appeared is still on the way.
            let stays = truth.place(entity, picture.at - 1000.0).is_some();
            if stays && here.is_some_and(|here| distance(here.position, own.position) < NEAR) {
                self.report.near += 1;
                let drawn = picture.entities.iter().any(|&(other, _)| other == entity);
                self.report.missing += u64::from(!drawn);
            }
        }
    }

    /// From one picture of an entity to the next. `before` is where it really was in the last one.
    fn step(&mut self, track: Track, shown: Shown, real: Place, before: Place) -> Track {
        let lasts = shown.now.saturating_sub(track.last.now);
        let seconds = lasts.as_secs_f64();
        let way = from_to(track.last.position, shown.position);
        // Where it really went, at the speed that the time between the pictures asks for: the clock of the screen can
        // run a little faster or slower.
        let passed = (shown.at - track.last.at) / 1000.0;
        let right = from_to(before.position, real.position).map(|axis| {
            if passed == 0.0 {
                0.0
            } else {
                axis / passed * seconds
            }
        });
        let off = distance(way, right);
        let (way, along) = (length(way), way[0] * right[0] + way[1] * right[1]);
        // Between two pictures the real speed can change. The higher one is allowed.
        let speed = before.speed.max(real.speed);
        let pace = Pace::of(speed);
        let step = speed * seconds;
        let too_far = way > step * (1.0 + UNEVEN);
        let backward = along < 0.0 && way > step * UNEVEN;
        let jump = if too_far || backward { off } else { 0.0 };
        let visible = jump >= self.visible;
        let moves = pace != Pace::Standing && real.speed >= STANDS;
        let frozen = moves && way < FROZEN_BELOW * real.speed * seconds;

        let movement = self.report.movements.entry(pace).or_default();
        movement.watched += seconds;
        movement.jump.add(jump);
        movement.jumps += u64::from(visible);
        movement.error.add(distance(shown.position, real.position));
        if !visible && !frozen && seconds > 0.0 {
            movement.jitter.add(off / seconds);
        }
        if !frozen {
            end_freeze(&mut self.report, &track);
        }
        Track {
            last: shown,
            frozen: if frozen {
                track.frozen + lasts
            } else {
                Duration::ZERO
            },
            pace,
        }
    }
}

fn end_freeze(report: &mut Report, track: &Track) {
    if track.frozen >= SHORTEST_FREEZE {
        let movement = report.movements.entry(track.pace).or_default();
        movement.freezes.add(track.frozen.as_secs_f64());
    }
}

fn from_to(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [b[0] - a[0], b[1] - a[1]]
}

fn length(way: [f64; 2]) -> f64 {
    way[0].hypot(way[1])
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    length(from_to(a, b))
}
