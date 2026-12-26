use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_network::Datagrams;

use crate::bench::random::Random;

/// A slow connection drops what would wait longer than this, as a home router does.
const LONGEST_QUEUE: Duration = Duration::from_millis(250);

/// The connection of one player, the same in both directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    pub delay: Duration,
    /// Each datagram takes up to this much more. Above the time between two, they overtake each other.
    pub jitter: Duration,
    /// Out of 100 datagrams, how many are lost.
    pub lost: u8,
    /// `None` for one that is never full.
    pub bytes_per_second: Option<u32>,
}

impl Quality {
    pub const PERFECT: Self = Self::new(0, 0, 0, None);

    const fn new(delay: u64, jitter: u64, lost: u8, bytes_per_second: Option<u32>) -> Self {
        Self {
            delay: Duration::from_millis(delay),
            jitter: Duration::from_millis(jitter),
            lost,
            bytes_per_second,
        }
    }

    /// The connections that have a name. The figures are starting values, from no measurement.
    pub const NAMED: [(&str, Self); 6] = [
        ("perfect", Self::PERFECT),
        ("fiber", Self::new(8, 3, 0, None)),
        ("wifi", Self::new(15, 20, 1, None)),
        ("mobile", Self::new(45, 40, 2, None)),
        ("poor", Self::new(100, 100, 5, None)),
        // 512 kbit/s, half of what a gateway may send to one player.
        ("narrow", Self::new(30, 10, 0, Some(64_000))),
    ];

    pub fn named(name: &str) -> Option<Self> {
        let named = Self::NAMED.iter().find(|(other, _)| *other == name);
        named.map(|&(_, quality)| quality)
    }
}

/// One way of a connection.
#[derive(Debug, Default)]
struct Way {
    /// By the time of arrival, then by order of departure.
    flying: BTreeMap<(Duration, u64), (SocketAddr, Vec<u8>)>,
    departures: u64,
    /// When the last datagram has left the queue.
    free_at: Duration,
}

impl Way {
    fn depart(
        &mut self,
        now: Duration,
        quality: Quality,
        random: &mut Random,
        address: SocketAddr,
        payload: Vec<u8>,
    ) {
        let start = self.free_at.max(now);
        if start.saturating_sub(now) > LONGEST_QUEUE {
            return;
        }
        if let Some(rate) = quality.bytes_per_second {
            let bytes = u32::try_from(payload.len()).unwrap_or(u32::MAX);
            self.free_at = start + Duration::from_secs(1) * bytes / rate.max(1);
        }
        if random.percent(quality.lost) {
            return;
        }
        let arrives = self.free_at.max(now) + quality.delay + random.up_to(quality.jitter);
        self.departures += 1;
        self.flying
            .insert((arrives, self.departures), (address, payload));
    }

    fn arrive(&mut self, now: Duration) -> Option<(SocketAddr, Vec<u8>)> {
        let first = self.flying.first_entry()?;
        (first.key().0 <= now).then(|| first.remove())
    }
}

/// A socket behind a bad connection. It works on a real network as on one in memory.
///
/// Nothing moves on its own: call [`advance`](Self::advance) before each look at the socket.
#[derive(Debug)]
pub struct Link<D> {
    net: D,
    quality: Quality,
    random: Random,
    now: Duration,
    up: Way,
    down: Way,
}

impl<D: Datagrams> Link<D> {
    pub fn new(net: D, quality: Quality, seed: u64) -> Self {
        Self {
            net,
            quality,
            random: Random(seed),
            now: Duration::ZERO,
            up: Way::default(),
            down: Way::default(),
        }
    }

    /// Sets the time, sends what has crossed the connection by then, and takes in what has come.
    pub fn advance(&mut self, now: Duration) {
        self.now = now;
        while let Some((to, payload)) = self.up.arrive(now) {
            self.net.send(to, &payload);
        }
        while let Some((from, payload)) = self.net.receive() {
            self.down
                .depart(now, self.quality, &mut self.random, from, payload);
        }
    }

    /// Sends what is still on its way, at once. For a player who leaves.
    pub fn flush(mut self) {
        while let Some((_, (to, payload))) = self.up.flying.pop_first() {
            self.net.send(to, &payload);
        }
    }
}

impl<D: Datagrams> Datagrams for Link<D> {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        self.up.depart(
            self.now,
            self.quality,
            &mut self.random,
            to,
            payload.to_vec(),
        );
        // Without a delay, it leaves in this same call.
        while let Some((to, payload)) = self.up.arrive(self.now) {
            self.net.send(to, &payload);
        }
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        self.down.arrive(self.now)
    }
}
