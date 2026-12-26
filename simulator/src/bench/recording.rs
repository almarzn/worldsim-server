use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::{self, BufRead, Write},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use worldsim_core::Wish;

/// The first line of a file. A change that old programs would misread takes another number.
const HEADER: &str = r#"{"worldsim_recording":1}"#;
/// Between two copies of a player, so that they do not all act at the same instant.
const COPY_LATER: Duration = Duration::from_millis(370);

/// What one player does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Arrives,
    /// From now on, until the next one.
    Wishes(Wish),
    Leaves,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    /// Since the start of the recording.
    pub at: Duration,
    /// Not an entity: players are numbered from 0, in the order in which they first arrive.
    pub player: u32,
    pub act: Act,
}

/// What a crowd does over time.
///
/// It holds what players want, not where they are: that is for the server to decide, and it is what an optimization
/// may change by mistake. The events are in order of time. A player only wishes or leaves while it is there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recording {
    events: Vec<Event>,
}

/// An [`Act`] in a file.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Arrives,
    /// East and north.
    Wishes(f32, f32),
    Leaves,
}

#[derive(Debug)]
pub enum ReadError {
    File(io::Error),
    /// Not a recording, or one of another version.
    Header,
    /// The number of the line, from 1.
    Line(usize),
    /// Out of order, or from a player who is not there.
    Order(Event),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => write!(f, "cannot read the recording: {error}"),
            Self::Header => write!(f, "not a recording, or one of another version"),
            Self::Line(number) => write!(f, "line {number} of the recording is not an event"),
            Self::Order(event) => write!(f, "this event cannot come here: {event:?}"),
        }
    }
}

impl std::error::Error for ReadError {}

impl Recording {
    /// Puts `events` in order of time. Those of the same instant stay in the order given. Times are rounded down to
    /// 1 ms and wishes to 1/1000, as in a file, so that a recording is the same before and after.
    pub fn new(mut events: Vec<Event>) -> Result<Self, ReadError> {
        for event in &mut events {
            event.at = Duration::from_millis(whole_milliseconds(event.at));
            if let Act::Wishes(wish) = &mut event.act {
                *wish = rounded(*wish);
            }
        }
        events.sort_by_key(|event| event.at);
        let mut present = BTreeSet::new();
        for event in &events {
            let fits = match event.act {
                Act::Arrives => present.insert(event.player),
                Act::Wishes(_) => present.contains(&event.player),
                Act::Leaves => present.remove(&event.player),
            };
            if !fits {
                return Err(ReadError::Order(*event));
            }
        }
        Ok(Self { events })
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn duration(&self) -> Duration {
        self.events.last().map_or(Duration::ZERO, |event| event.at)
    }

    /// The most players there at once.
    pub fn most_players(&self) -> usize {
        let (mut now, mut most) = (0_usize, 0);
        for event in &self.events {
            match event.act {
                Act::Arrives => now += 1,
                Act::Leaves => now -= 1,
                Act::Wishes(_) => {}
            }
            most = most.max(now);
        }
        most
    }

    /// The same crowd with `scale` times the players: 0.5 keeps every other one, 2 has each one twice. A copy does the
    /// same a little later. `scale` counts as 0 if it is negative or not a number.
    #[must_use]
    pub fn scaled(&self, scale: f64) -> Self {
        // Player `p` stands for the whole numbers from `p * scale` to `(p + 1) * scale`.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a cast to u32 stops at its limits, and a crowd is far below"
        )]
        let first = |player: u32| (f64::from(player) * scale).round() as u32;
        let mut events = Vec::new();
        for event in &self.events {
            let copies = first(event.player)..first(event.player.saturating_add(1));
            for (copy, player) in (0_u32..).zip(copies) {
                events.push(Event {
                    at: event.at + COPY_LATER * copy,
                    player,
                    act: event.act,
                });
            }
        }
        events.sort_by_key(|event| event.at);
        Self { events }
    }

    /// The part of thread `index` out of `of`: each player is in exactly one.
    #[must_use]
    pub fn part(&self, index: u32, of: u32) -> Self {
        let events = self.events.iter().copied();
        Self {
            events: events
                .filter(|event| event.player % of.max(1) == index)
                .collect(),
        }
    }

    /// Both crowds together, those of `other` numbered after those of this one.
    #[must_use]
    pub fn with(&self, other: &Self) -> Self {
        let after = self
            .events
            .iter()
            .map(|event| event.player + 1)
            .max()
            .unwrap_or(0);
        let mut events = self.events.clone();
        events.extend(other.events.iter().map(|&event| Event {
            player: event.player + after,
            ..event
        }));
        events.sort_by_key(|event| event.at);
        Self { events }
    }

    /// One line of JSON per event, in milliseconds: `[1250,7,{"wishes":[0.6,0.8]}]`.
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        writeln!(out, "{HEADER}")?;
        for event in &self.events {
            let line = match event.act {
                Act::Arrives => Line::Arrives,
                Act::Wishes(wish) => Line::Wishes(wish.east(), wish.north()),
                Act::Leaves => Line::Leaves,
            };
            let at = whole_milliseconds(event.at);
            serde_json::to_writer(&mut *out, &(at, event.player, line))?;
            writeln!(out)?;
        }
        Ok(())
    }

    pub fn read(from: impl BufRead) -> Result<Self, ReadError> {
        let mut lines = from.lines();
        let header = lines.next().ok_or(ReadError::Header)?;
        if header.map_err(ReadError::File)? != HEADER {
            return Err(ReadError::Header);
        }
        let mut events = Vec::new();
        for (number, line) in (2..).zip(lines) {
            let line = line.map_err(ReadError::File)?;
            let (at, player, act): (u64, u32, Line) =
                serde_json::from_str(&line).map_err(|_| ReadError::Line(number))?;
            let act = match act {
                Line::Arrives => Act::Arrives,
                Line::Wishes(east, north) => {
                    Act::Wishes(Wish::new(east, north).ok_or(ReadError::Line(number))?)
                }
                Line::Leaves => Act::Leaves,
            };
            events.push(Event {
                at: Duration::from_millis(at),
                player,
                act,
            });
        }
        Self::new(events)
    }
}

fn whole_milliseconds(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

fn rounded(wish: Wish) -> Wish {
    let (east, north) = (wish.east() * 1000.0, wish.north() * 1000.0);
    let near = (east.round() / 1000.0, north.round() / 1000.0);
    // Longer than 1, it would be changed again when it is read.
    let (east, north) = if near.0.hypot(near.1) <= 1.0 {
        near
    } else {
        (east.trunc() / 1000.0, north.trunc() / 1000.0)
    };
    Wish::new(east, north).unwrap_or(wish)
}

/// Plays the events of a recording: who is there, and what each one wishes.
#[derive(Debug)]
pub(crate) struct Playback<'a> {
    left: &'a [Event],
    present: BTreeMap<u32, Wish>,
}

impl<'a> Playback<'a> {
    pub(crate) fn new(recording: &'a Recording) -> Self {
        Self {
            left: &recording.events,
            present: BTreeMap::new(),
        }
    }

    pub(crate) fn advance(&mut self, now: Duration) {
        while let Some((event, left)) = self.left.split_first()
            && event.at <= now
        {
            self.left = left;
            match event.act {
                Act::Arrives => {
                    self.present.insert(event.player, Wish::STAY);
                }
                Act::Wishes(wish) => {
                    self.present.insert(event.player, wish);
                }
                Act::Leaves => {
                    self.present.remove(&event.player);
                }
            }
        }
    }

    pub(crate) fn present(&self) -> &BTreeMap<u32, Wish> {
        &self.present
    }
}
