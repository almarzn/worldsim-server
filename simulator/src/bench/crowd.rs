use std::{
    collections::{BTreeMap, VecDeque},
    net::SocketAddr,
    time::Duration,
};

use worldsim_core::{EntityId, Tick};
use worldsim_network::{Client, Connection, Datagrams, Sequence};

use crate::bench::{
    Act, Event, Judge, Link, Quality, Recording, Report, Screen, Truth,
    screen::{milliseconds, world_time},
};

/// Which players look at their screen, and how.
#[derive(Clone, Copy, Debug)]
pub struct Watch {
    /// Those with the lowest numbers.
    pub players: u32,
    /// The least jump that counts as visible, in meters.
    pub visible: f64,
}

/// The players of a recording, each with its own client and its own connection. Nothing here reads a clock.
///
/// The entity of player `n` is `first_entity + n`.
pub struct Crowd<'a, D> {
    gateways: Vec<SocketAddr>,
    first_entity: u64,
    quality: Quality,
    watch: Watch,
    left: &'a [Event],
    /// When the recording starts.
    start: Duration,
    players: BTreeMap<u32, Player<D>>,
    arrivals: u64,
    judge: Judge,
    /// Sessions that were lost.
    lost: u64,
    attendance: Attendance,
}

/// Added up over every update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attendance {
    pub present: u64,
    pub connected: u64,
}

struct Player<D> {
    client: Client,
    net: Link<D>,
    connected: bool,
    screen: Option<Screen>,
    seen: Tick,
    /// The inputs that no zone has applied yet, and when each left.
    unanswered: VecDeque<(Sequence, Duration)>,
}

impl<D> Player<D> {
    /// How long each input took to count, as the player finds out.
    fn time_answers(&mut self, now: Duration, judge: &mut Judge) {
        let sent = self.client.sent();
        if self.unanswered.back().is_none_or(|&(last, _)| last < sent) {
            self.unanswered.push_back((sent, now));
        }
        let Some(applied) = self.client.view().applied() else {
            // It is not in the world yet.
            self.unanswered.clear();
            return;
        };
        while let Some(&(sequence, left)) = self.unanswered.front()
            && sequence <= applied
        {
            judge.answer(now.saturating_sub(left));
            self.unanswered.pop_front();
        }
    }
}

impl<'a, D: Datagrams> Crowd<'a, D> {
    /// The first event of `recording` happens at `start`. All times count from the instant of tick 0.
    pub fn new(
        recording: &'a Recording,
        start: Duration,
        gateways: Vec<SocketAddr>,
        first_entity: u64,
        quality: Quality,
        watch: Watch,
    ) -> Self {
        Self {
            gateways,
            first_entity,
            quality,
            left: recording.events(),
            start,
            players: BTreeMap::new(),
            arrivals: 0,
            judge: Judge::new(watch.visible),
            watch,
            lost: 0,
            attendance: Attendance::default(),
        }
    }

    pub fn connected(&self) -> usize {
        self.players
            .values()
            .filter(|player| player.connected)
            .count()
    }

    pub fn present(&self) -> usize {
        self.players.len()
    }

    pub fn attendance(&self) -> Attendance {
        self.attendance
    }

    /// Sessions lost so far, by a player who had not left.
    pub fn lost(&self) -> u64 {
        self.lost
    }

    /// Everyone does what they have to by `now`. A new player gets the socket that `socket` opens.
    pub fn update<E>(
        &mut self,
        now: Duration,
        mut socket: impl FnMut() -> Result<D, E>,
    ) -> Result<(), E> {
        while let Some((event, left)) = self.left.split_first()
            && self.start + event.at <= now
        {
            self.left = left;
            match event.act {
                Act::Arrives => self.arrive(event.player, socket()?),
                Act::Wishes(wish) => {
                    if let Some(player) = self.players.get_mut(&event.player) {
                        player.client.wish(wish);
                    }
                }
                Act::Leaves => self.leave(now, event.player),
            }
        }
        for (&number, player) in &mut self.players {
            player.net.advance(now);
            player.client.update(now, &mut player.net);
            let view = player.client.view();
            let connected = view.connection() == Connection::Connected;
            self.lost += u64::from(player.connected && !connected);
            player.connected = connected;
            self.attendance.present += 1;
            self.attendance.connected += u64::from(connected);
            if player.screen.is_some() {
                player.time_answers(now, &mut self.judge);
            }
            let view = player.client.view();
            if let Some(screen) = &mut player.screen {
                screen.hear(now, view);
                if view.tick() > player.seen {
                    player.seen = view.tick();
                    let watcher = EntityId(self.first_entity + u64::from(number));
                    self.judge.state(now, watcher, world_time(view.tick().0));
                }
            }
        }
        Ok(())
    }

    /// Every watcher draws a picture.
    pub fn draw(&mut self, now: Duration) {
        for (&number, player) in &self.players {
            if let Some(screen) = &player.screen
                && let Some(at) = screen.shows(now)
            {
                let watcher = EntityId(self.first_entity + u64::from(number));
                let entities = screen
                    .picture(now, at)
                    .map(|(id, [x, y, _])| (id, [x, y]))
                    .collect();
                self.judge.picture(now, watcher, at, entities);
            }
        }
    }

    /// Adds to `truth` what the watchers were told, for when nobody can ask the server.
    pub fn tell(&self, truth: &mut Truth) {
        for player in self.players.values() {
            if player.screen.is_some() {
                let view = player.client.view();
                for sighting in view.others().chain(view.own()) {
                    truth.note(sighting.tick, &sighting.state);
                }
            }
        }
    }

    /// Judges the pictures drawn a while ago, then lets `truth` forget what is older.
    pub fn judge(&mut self, now: Duration, truth: &mut Truth) {
        self.judge.settle(now, truth);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a time of the world is a tick, in milliseconds"
        )]
        let tick = (milliseconds(now) / world_time(1)) as u64;
        truth.forget(Tick(tick));
    }

    /// Everyone leaves, and the last pictures are judged.
    pub fn report(mut self, now: Duration, truth: &Truth) -> Report {
        while let Some((&number, _)) = self.players.first_key_value() {
            self.leave(now, number);
        }
        self.judge.report(truth)
    }

    fn arrive(&mut self, number: u32, socket: D) {
        self.arrivals += 1;
        // Each visit has other nonces and another luck on the network.
        let seed = (u64::from(number) << 32) ^ self.arrivals;
        let entity = EntityId(self.first_entity + u64::from(number));
        let player = Player {
            client: Client::new(entity, self.gateways.clone(), seed),
            net: Link::new(socket, self.quality, !seed),
            connected: false,
            screen: (number < self.watch.players).then(Screen::default),
            seen: Tick(0),
            unanswered: VecDeque::new(),
        };
        self.players.insert(number, player);
    }

    fn leave(&mut self, now: Duration, number: u32) {
        if let Some(mut player) = self.players.remove(&number) {
            if let Some(&(_, left)) = player.unanswered.front() {
                self.judge.answer(now.saturating_sub(left));
            }
            player.client.leave(&mut player.net);
            player.net.flush();
            self.judge
                .leave(now, EntityId(self.first_entity + u64::from(number)));
        }
    }
}
