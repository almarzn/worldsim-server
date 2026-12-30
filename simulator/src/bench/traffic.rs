use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU16,
    time::Duration,
};

use worldsim_bus::{Edge, MustArrive, Passing, ZoneBus, ZoneNews};
use worldsim_core::{TICKS_PER_SECOND, ZoneId};
use worldsim_world_messages::{Ticket, TooLarge};
use worldsim_zones::{FixedGrid, GridError, MIN_ZONE_SIDE, ZoneLayout};

use crate::bench::{Spread, screen::milliseconds};

/// What the zones of a world tell each other. The shares come from the prototype in `prototypes/zoning`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Traffic {
    pub players: u32,
    pub zones: u16,
    /// Ghosts for each player.
    pub ghosts: f64,
    pub ghost_bytes: usize,
    /// Players who change zone, for each player and each second.
    pub handovers: f64,
    pub handover_bytes: usize,
    /// Shots that hit someone of another zone, for each player and each second. A guess.
    pub hits: f64,
}

impl Traffic {
    pub fn of(players: u32, zones: u16) -> Self {
        Self {
            players,
            zones: zones.max(2),
            ghosts: 0.249,
            ghost_bytes: 40,
            handovers: 7.9 / 3600.0,
            handover_bytes: 2000,
            hits: 0.02,
        }
    }

    /// A grid with this many zones, as near to a square as it can be.
    pub fn layout(&self) -> Result<FixedGrid, GridError> {
        let rows = (1..=self.zones)
            .take_while(|rows| u32::from(*rows).pow(2) <= u32::from(self.zones))
            .filter(|rows| self.zones.is_multiple_of(*rows))
            .last()
            .unwrap_or(1);
        let count = |count| NonZeroU16::new(count).unwrap_or(NonZeroU16::MIN);
        FixedGrid::new(
            0.0,
            0.0,
            MIN_ZONE_SIDE,
            count(self.zones / rows),
            count(rows),
        )
    }
}

/// What a zone saw of the traffic. Times are in milliseconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    /// From one zone to the other.
    pub ghosts: Spread,
    /// Handovers and hits, from one zone to the other.
    pub must_arrive: Spread,
    /// From the first sending to the acknowledgment.
    pub acknowledged: Spread,
    pub ghosts_sent: u64,
    pub must_arrive_sent: u64,
    pub bytes_sent: u64,
    /// The same handover or hit once more.
    pub repeated: u64,
    /// How late a zone was for its own tick. Above a few milliseconds, this machine is too busy, and the other figures
    /// say more about it than about the bus.
    pub late: Spread,
}

impl Heard {
    pub fn merge(&mut self, other: &Self) {
        self.ghosts.merge(&other.ghosts);
        self.must_arrive.merge(&other.must_arrive);
        self.acknowledged.merge(&other.acknowledged);
        self.ghosts_sent += other.ghosts_sent;
        self.must_arrive_sent += other.must_arrive_sent;
        self.bytes_sent += other.bytes_sent;
        self.repeated += other.repeated;
        self.late.merge(&other.late);
    }
}

/// A number that starts each payload, then when it was sent, in nanoseconds.
const HEAD: usize = 16;

fn payload(number: u64, now: Duration, size: usize) -> Vec<u8> {
    let nanos = u64::try_from(now.as_nanos()).unwrap_or(u64::MAX);
    let mut bytes = Vec::with_capacity(size.max(HEAD));
    bytes.extend(number.to_le_bytes());
    bytes.extend(nanos.to_le_bytes());
    bytes.resize(size.max(HEAD), 0);
    bytes
}

fn head(payload: &[u8]) -> Option<(u64, Duration)> {
    let (number, rest) = payload.split_first_chunk()?;
    let (nanos, _) = rest.split_first_chunk()?;
    Some((
        u64::from_le_bytes(*number),
        Duration::from_nanos(u64::from_le_bytes(*nanos)),
    ))
}

/// One zone that says what a real one would, and measures what it hears. All zones must share one clock.
pub struct ZoneTraffic<B> {
    bus: B,
    zone: ZoneId,
    neighbors: Vec<ZoneId>,
    traffic: Traffic,
    next_tick: Duration,
    numbers: u64,
    /// What is owed to the neighbors, below 1.
    handovers: f64,
    hits: f64,
    unanswered: BTreeMap<Ticket, Duration>,
    taken: BTreeSet<(ZoneId, u64)>,
    heard: Heard,
}

impl<B: ZoneBus> ZoneTraffic<B> {
    /// Its first tick is at `start`.
    pub fn new(
        bus: B,
        zone: ZoneId,
        layout: &impl ZoneLayout,
        traffic: Traffic,
        start: Duration,
    ) -> Self {
        Self {
            bus,
            zone,
            neighbors: layout.neighbors(zone),
            traffic,
            next_tick: start,
            numbers: 0,
            handovers: 0.0,
            hits: 0.0,
            unanswered: BTreeMap::new(),
            taken: BTreeSet::new(),
            heard: Heard::default(),
        }
    }

    /// Call often. While `sends`, it says 20 times per second what a zone has to.
    pub fn update(&mut self, now: Duration, sends: bool) -> Result<(), TooLarge> {
        self.listen(now);
        if sends && now >= self.next_tick {
            let late = now.saturating_sub(self.next_tick);
            self.heard.late.add(milliseconds(late));
            self.next_tick = self.next_tick.max(now.saturating_sub(PERIOD)) + PERIOD;
            self.speak(now)?;
        }
        Ok(())
    }

    /// Handovers and hits without an acknowledgment.
    pub fn unanswered(&self) -> usize {
        self.unanswered.len()
    }

    pub fn heard(self) -> Heard {
        self.heard
    }

    fn listen(&mut self, now: Duration) {
        while let Some(news) = self.bus.receive() {
            match news {
                ZoneNews::Passing(Passing::Ghosts(edge)) => {
                    if let Some((_, sent)) = head(&edge.payload) {
                        let took = now.saturating_sub(sent);
                        self.heard.ghosts.add(milliseconds(took));
                    }
                }
                ZoneNews::MustArrive { delivery, message } => {
                    self.bus.acknowledge(delivery);
                    let (MustArrive::Handover(edge)
                    | MustArrive::Hit(edge)
                    | MustArrive::Push(edge)) = message;
                    if let Some((number, sent)) = head(&edge.payload) {
                        if self.taken.insert((edge.from, number)) {
                            let took = now.saturating_sub(sent);
                            self.heard.must_arrive.add(milliseconds(took));
                        } else {
                            self.heard.repeated += 1;
                        }
                    }
                }
                ZoneNews::Acknowledged(ticket) => {
                    if let Some(sent) = self.unanswered.remove(&ticket) {
                        let took = now.saturating_sub(sent);
                        self.heard.acknowledged.add(milliseconds(took));
                    }
                }
                ZoneNews::Passing(Passing::Lanes(_) | Passing::Load { .. }) => {}
            }
        }
    }

    fn speak(&mut self, now: Duration) -> Result<(), TooLarge> {
        let players = f64::from(self.traffic.players) / f64::from(self.traffic.zones);
        let sides = u32::try_from(self.neighbors.len()).unwrap_or(1).max(1);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a few hundred ghosts"
        )]
        let ghosts = (players * self.traffic.ghosts / f64::from(sides)).ceil() as usize;
        for to in self.neighbors.clone() {
            let edge = self.edge(to, now, ghosts * self.traffic.ghost_bytes);
            self.bus.send(Passing::Ghosts(edge))?;
            self.heard.ghosts_sent += 1;
        }
        self.handovers += players * self.traffic.handovers / TICKS;
        while self.handovers >= 1.0 {
            self.handovers -= 1.0;
            let edge = self.edge(self.next_neighbor(), now, self.traffic.handover_bytes);
            self.send(now, MustArrive::Handover(edge))?;
        }
        self.hits += players * self.traffic.hits / TICKS;
        while self.hits >= 1.0 {
            self.hits -= 1.0;
            let edge = self.edge(self.next_neighbor(), now, HEAD);
            self.send(now, MustArrive::Hit(edge))?;
        }
        Ok(())
    }

    fn send(&mut self, now: Duration, message: MustArrive) -> Result<(), TooLarge> {
        let ticket = self.bus.send_until_acknowledged(message)?;
        self.unanswered.insert(ticket, now);
        self.heard.must_arrive_sent += 1;
        Ok(())
    }

    fn next_neighbor(&self) -> ZoneId {
        let turn = usize::try_from(self.heard.must_arrive_sent).unwrap_or(0) % self.neighbors.len();
        self.neighbors[turn]
    }

    fn edge(&mut self, to: ZoneId, now: Duration, size: usize) -> Edge {
        self.numbers += 1;
        let payload = payload(self.numbers, now, size);
        self.heard.bytes_sent += payload.len() as u64;
        Edge {
            from: self.zone,
            to,
            payload,
        }
    }
}

const PERIOD: Duration = Duration::from_millis(1000 / TICKS_PER_SECOND);
#[expect(clippy::cast_precision_loss, reason = "20 is exact")]
const TICKS: f64 = TICKS_PER_SECOND as f64;
