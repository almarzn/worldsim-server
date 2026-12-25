//! What the bots measured.

use std::{fmt, time::Duration};

/// Over one window of time. Bytes are those of the datagrams, without the headers of UDP and IP.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Figures {
    pub bots: usize,
    pub connected: usize,
    pub window: Duration,
    /// From the start of each bot that has connected to its first session.
    pub time_to_connect: Vec<Duration>,
    /// Newer ticks that reached a bot, all bots together.
    pub states: u64,
    /// The longest time that a connected bot went without a newer tick.
    pub longest_gap: Duration,
    /// Other players in sight, all bots together.
    pub in_sight: usize,
    pub received: u64,
    pub sent: u64,
    /// Sessions that were lost.
    pub lost: u64,
    /// The longest time between two looks at the same bot. A bot sends one input per look at most: above 50 ms, the
    /// machine is too busy for this many bots, and the other figures say more about them than about the server.
    pub slowest_round: Duration,
}

impl Figures {
    /// Adds the figures of other bots over the same window.
    pub fn merge(&mut self, other: Self) {
        self.bots += other.bots;
        self.connected += other.connected;
        self.window = self.window.max(other.window);
        self.time_to_connect.extend(other.time_to_connect);
        self.states += other.states;
        self.longest_gap = self.longest_gap.max(other.longest_gap);
        self.in_sight += other.in_sight;
        self.received += other.received;
        self.sent += other.sent;
        self.lost += other.lost;
        self.slowest_round = self.slowest_round.max(other.slowest_round);
    }

    /// `total` for each connected player and each second.
    #[expect(clippy::cast_precision_loss, reason = "a figure to read")]
    pub fn per_player_second(&self, total: u64) -> f64 {
        let seconds = self.window.as_secs_f64() * self.connected as f64;
        if seconds > 0.0 {
            total as f64 / seconds
        } else {
            0.0
        }
    }

    /// The time that `percent` out of 100 connections stayed within.
    pub fn time_to_connect(&self, percent: usize) -> Option<Duration> {
        let mut times = self.time_to_connect.clone();
        times.sort_unstable();
        let last = (times.len() * percent).div_ceil(100).checked_sub(1)?;
        times.get(last).copied()
    }
}

impl fmt::Display for Figures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{} connected", self.connected, self.bots)?;
        if let [Some(half), Some(most), Some(all)] =
            [50, 99, 100].map(|percent| self.time_to_connect(percent))
        {
            write!(
                f,
                ", to connect 50% {half:.0?} 99% {most:.0?} max {all:.0?}"
            )?;
        }
        write!(
            f,
            ", {:.1} states/s, longest gap {:.0?}, {} in sight, in {:.0} B/s out {:.0} B/s per player, \
             {:.2} MB/s in all, {} sessions lost, slowest round {:.0?}",
            self.per_player_second(self.states),
            self.longest_gap,
            self.in_sight.checked_div(self.connected).unwrap_or(0),
            self.per_player_second(self.received),
            self.per_player_second(self.sent),
            self.per_player_second(self.received + self.sent) * total_players(self.connected) / 1e6,
            self.lost,
            self.slowest_round,
        )
    }
}

fn total_players(connected: usize) -> f64 {
    u32::try_from(connected).map_or(f64::MAX, f64::from)
}
