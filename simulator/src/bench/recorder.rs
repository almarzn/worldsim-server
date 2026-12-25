use std::{collections::BTreeMap, time::Duration};

use worldsim_core::{EntityId, Wish};

use crate::bench::{Act, Event, ReadError, Recording};

/// A player who says nothing for this long has left. One who comes back sooner has another connection.
const LEFT_AFTER: Duration = Duration::from_secs(3);

/// Makes a [`Recording`] of the inputs that reach a zone. It keeps no entity ID: players get numbers.
#[derive(Debug, Default)]
pub struct Recorder {
    events: Vec<Event>,
    players: BTreeMap<EntityId, Player>,
}

#[derive(Debug)]
struct Player {
    number: u32,
    /// The connection, then the number of the packet, as the zone orders them.
    newest: (u64, u32),
    wish: Wish,
    heard: Duration,
    present: bool,
}

impl Recorder {
    /// One input that reached the zone. `now` is since the start of the recording. A late or repeated packet changes
    /// nothing, as in the zone.
    pub fn hear(&mut self, now: Duration, entity: EntityId, newest: (u64, u32), wish: Wish) {
        let next = u32::try_from(self.players.len()).unwrap_or(u32::MAX);
        let player = self.players.entry(entity).or_insert(Player {
            number: next,
            newest: (0, 0),
            wish: Wish::STAY,
            heard: now,
            present: false,
        });
        if newest <= player.newest {
            return;
        }
        let other_visit =
            newest.0 != player.newest.0 || now.saturating_sub(player.heard) >= LEFT_AFTER;
        player.newest = newest;
        if player.present && other_visit {
            self.events.push(Event {
                at: player.heard,
                player: player.number,
                act: Act::Leaves,
            });
            player.present = false;
        }
        player.heard = now;
        let arrives = !player.present;
        if arrives {
            player.present = true;
            player.wish = Wish::STAY;
            self.events.push(Event {
                at: now,
                player: player.number,
                act: Act::Arrives,
            });
        }
        if wish != player.wish {
            player.wish = wish;
            self.events.push(Event {
                at: now,
                player: player.number,
                act: Act::Wishes(wish),
            });
        }
    }

    /// Ends the recording. Whoever is still there leaves when it was last heard.
    pub fn finish(mut self) -> Result<Recording, ReadError> {
        for player in self.players.values().filter(|player| player.present) {
            self.events.push(Event {
                at: player.heard,
                player: player.number,
                act: Act::Leaves,
            });
        }
        Recording::new(self.events)
    }
}
