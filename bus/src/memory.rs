use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

use worldsim_world_messages::{
    CaughtUp, Delivery, Filter, Name, Ticket, Timestamp, TooLarge, WorldBus, WorldMessage,
    WorldNews,
};

use crate::{KNOWS_COPIES_FOR, MustArrive, Passing, Place, Reader, ZoneBus, ZoneNews, check_size};

/// What goes wrong between two programs. It applies to every message, acknowledgments included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Faults {
    /// Out of 100 messages, how many are lost. Below 100, or nothing ever arrives.
    pub lost: u8,
    /// Out of 100 messages, how many arrive twice.
    pub repeated: u8,
    /// A message takes 1 round, plus up to this many. Above 0, messages overtake each other.
    pub longest_delay: u64,
}

impl Faults {
    pub const NONE: Self = Self {
        lost: 0,
        repeated: 0,
        longest_delay: 0,
    };
}

/// Every program on one bus, in memory. Same seed and same calls, same run (rule 23).
///
/// Nothing moves on its own: each call to [`advance`](Self::advance) is one round. Dropping one of its buses is how a
/// program dies.
#[derive(Clone)]
pub struct MemoryNetwork(Rc<RefCell<Network>>);

impl MemoryNetwork {
    pub fn new(seed: u64, faults: Faults, now: Timestamp) -> Self {
        Self(Rc::new(RefCell::new(Network {
            now,
            round: 0,
            faults,
            random: Random(seed),
            last_id: 0,
            flying: BTreeMap::new(),
            stream: Vec::new(),
            stored_keys: BTreeMap::new(),
            consumers: BTreeMap::new(),
            world_desks: BTreeMap::new(),
            zone_desks: BTreeMap::new(),
        })))
    }

    /// One round: what is due arrives, and what got no answer leaves again.
    pub fn advance(&self, now: Timestamp) {
        let mut network = self.0.borrow_mut();
        network.now = now;
        network.round += 1;
        network.deliver_due();
        network.resend();
        network.answer_catch_ups();
    }

    pub fn world(&self, reader: Reader, filters: &[Filter]) -> MemoryWorldBus {
        let mut network = self.0.borrow_mut();
        let desk = network.new_id();
        let most_unanswered = reader.most_unanswered();
        let (key, start) = match reader {
            Reader::Resume(name) => (ConsumerKey::Named(name), 0),
            Reader::Since(time) => (
                ConsumerKey::Desk(desk),
                network.stream.partition_point(|stored| stored.at < time),
            ),
        };
        let consumer = network
            .consumers
            .entry(key.clone())
            .or_insert_with(|| Consumer {
                desk,
                filters: Vec::new(),
                next: start,
                most_unanswered,
                unanswered: BTreeMap::new(),
            });
        consumer.desk = desk;
        consumer.filters = filters.to_vec();
        network.world_desks.insert(desk, WorldDesk::default());
        MemoryWorldBus {
            network: self.clone(),
            desk,
            consumer: key,
        }
    }

    pub fn zone(&self, place: Place) -> MemoryZoneBus {
        let mut network = self.0.borrow_mut();
        let desk = network.new_id();
        network.zone_desks.insert(
            desk,
            ZoneDesk {
                place,
                outbox: BTreeMap::new(),
                news: VecDeque::new(),
            },
        );
        MemoryZoneBus {
            network: self.clone(),
            desk,
        }
    }

    /// Stores these bytes as they are, as a faulty program would.
    pub fn inject(&self, subject: &str, payload: &[u8]) {
        let mut network = self.0.borrow_mut();
        let at = network.now;
        network.stream.push(Stored {
            at,
            subject: subject.to_owned(),
            payload: payload.to_vec(),
        });
    }
}

pub struct MemoryWorldBus {
    network: MemoryNetwork,
    desk: u64,
    consumer: ConsumerKey,
}

impl WorldBus for MemoryWorldBus {
    fn publish(&mut self, message: &WorldMessage) -> Result<Ticket, TooLarge> {
        let payload = message.encode();
        check_size(&payload)?;
        let mut network = self.network.0.borrow_mut();
        let ticket = Ticket(network.new_id());
        let sending = Sending {
            what: Publication {
                subject: message.subject(),
                key: message.key(),
                payload,
            },
            next_try: 0,
        };
        if let Some(desk) = network.world_desks.get_mut(&self.desk) {
            desk.outbox.insert(ticket, sending);
        }
        Ok(ticket)
    }

    fn receive(&mut self) -> Option<WorldNews> {
        let mut network = self.network.0.borrow_mut();
        network
            .world_desks
            .get_mut(&self.desk)
            .and_then(|desk| desk.news.pop_front())
    }

    fn acknowledge(&mut self, delivery: Delivery) {
        let consumer = self.consumer.clone();
        self.network
            .0
            .borrow_mut()
            .transmit(&Packet::Read { consumer, delivery });
    }

    fn catch_up(&mut self, now: Timestamp) {
        let mut network = self.network.0.borrow_mut();
        let held = network.stream.len();
        if let Some(desk) = network.world_desks.get_mut(&self.desk) {
            desk.catch_ups.truncate(1);
            desk.catch_ups.push(CatchUp {
                caught_up: CaughtUp { asked_at: now },
                consumer: self.consumer.clone(),
                held,
            });
        }
    }
}

impl Drop for MemoryWorldBus {
    fn drop(&mut self) {
        let mut network = self.network.0.borrow_mut();
        network.world_desks.remove(&self.desk);
        network.consumers.remove(&ConsumerKey::Desk(self.desk));
    }
}

pub struct MemoryZoneBus {
    network: MemoryNetwork,
    desk: u64,
}

impl ZoneBus for MemoryZoneBus {
    fn send(&mut self, message: Passing) -> Result<(), TooLarge> {
        check_size(message.payload())?;
        self.network
            .0
            .borrow_mut()
            .transmit(&Packet::Passing(message));
        Ok(())
    }

    fn send_until_acknowledged(&mut self, message: MustArrive) -> Result<Ticket, TooLarge> {
        check_size(&message.edge().payload)?;
        let mut network = self.network.0.borrow_mut();
        let ticket = Ticket(network.new_id());
        let sending = Sending {
            what: message,
            next_try: 0,
        };
        if let Some(desk) = network.zone_desks.get_mut(&self.desk) {
            desk.outbox.insert(ticket, sending);
        }
        Ok(ticket)
    }

    fn give_up(&mut self, ticket: Ticket) {
        let mut network = self.network.0.borrow_mut();
        if let Some(desk) = network.zone_desks.get_mut(&self.desk) {
            desk.outbox.remove(&ticket);
        }
    }

    fn receive(&mut self) -> Option<ZoneNews> {
        let mut network = self.network.0.borrow_mut();
        network
            .zone_desks
            .get_mut(&self.desk)
            .and_then(|desk| desk.news.pop_front())
    }

    fn acknowledge(&mut self, delivery: Delivery) {
        self.network
            .0
            .borrow_mut()
            .transmit(&Packet::Arrived(Ticket(delivery.0)));
    }
}

impl Drop for MemoryZoneBus {
    fn drop(&mut self) {
        self.network.0.borrow_mut().zone_desks.remove(&self.desk);
    }
}

struct Network {
    now: Timestamp,
    round: u64,
    faults: Faults,
    random: Random,
    last_id: u64,
    /// By the round of arrival, then by order of departure.
    flying: BTreeMap<(u64, u64), Packet>,
    stream: Vec<Stored>,
    /// When the last message of each key was stored.
    stored_keys: BTreeMap<String, Timestamp>,
    consumers: BTreeMap<ConsumerKey, Consumer>,
    /// What each running program holds. A program that dies takes it away.
    world_desks: BTreeMap<u64, WorldDesk>,
    zone_desks: BTreeMap<u64, ZoneDesk>,
}

struct Stored {
    at: Timestamp,
    subject: String,
    payload: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ConsumerKey {
    Named(Name),
    Desk(u64),
}

/// How far one reader got in the stream. It outlives the program that reads.
struct Consumer {
    desk: u64,
    filters: Vec<Filter>,
    /// The first index of the stream that it did not look at yet.
    next: usize,
    most_unanswered: usize,
    /// Indexes without an acknowledgment, with the round to send them again.
    unanswered: BTreeMap<usize, u64>,
}

#[derive(Default)]
struct WorldDesk {
    outbox: BTreeMap<Ticket, Sending<Publication>>,
    /// The question that waits for an answer, then the newest one.
    catch_ups: Vec<CatchUp>,
    news: VecDeque<WorldNews>,
}

struct ZoneDesk {
    place: Place,
    outbox: BTreeMap<Ticket, Sending<MustArrive>>,
    news: VecDeque<ZoneNews>,
}

struct Sending<T> {
    what: T,
    next_try: u64,
}

#[derive(Clone)]
struct Publication {
    subject: String,
    key: String,
    payload: Vec<u8>,
}

struct CatchUp {
    caught_up: CaughtUp,
    consumer: ConsumerKey,
    /// The length of the stream when the reader asked.
    held: usize,
}

#[derive(Clone)]
enum Packet {
    Publish {
        desk: u64,
        ticket: Ticket,
        publication: Publication,
    },
    Stored {
        desk: u64,
        ticket: Ticket,
    },
    Message {
        consumer: ConsumerKey,
        index: usize,
    },
    Read {
        consumer: ConsumerKey,
        delivery: Delivery,
    },
    Passing(Passing),
    MustArrive {
        ticket: Ticket,
        message: MustArrive,
    },
    Arrived(Ticket),
}

impl Network {
    fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn transmit(&mut self, packet: &Packet) {
        let copies = if self.random.percent(self.faults.lost) {
            0
        } else if self.random.percent(self.faults.repeated) {
            2
        } else {
            1
        };
        for _ in 0..copies {
            let delay = self.random.up_to(self.faults.longest_delay);
            let id = self.new_id();
            self.flying
                .insert((self.round + 1 + delay, id), packet.clone());
        }
    }

    /// Long enough for the slowest message and the slowest answer.
    fn next_try(&self) -> u64 {
        self.round + 2 * (1 + self.faults.longest_delay) + 1
    }

    fn deliver_due(&mut self) {
        while let Some(entry) = self.flying.first_entry() {
            if entry.key().0 > self.round {
                break;
            }
            let packet = entry.remove();
            self.arrive(packet);
        }
    }

    fn arrive(&mut self, packet: Packet) {
        match packet {
            Packet::Publish {
                desk,
                ticket,
                publication,
            } => {
                let known = self
                    .stored_keys
                    .get(&publication.key)
                    .is_some_and(|stored_at| self.now < stored_at.after(KNOWS_COPIES_FOR));
                if !known {
                    self.stored_keys.insert(publication.key, self.now);
                    self.stream.push(Stored {
                        at: self.now,
                        subject: publication.subject,
                        payload: publication.payload,
                    });
                }
                self.transmit(&Packet::Stored { desk, ticket });
            }
            Packet::Stored { desk, ticket } => {
                if let Some(desk) = self.world_desks.get_mut(&desk)
                    && desk.outbox.remove(&ticket).is_some()
                {
                    desk.news.push_back(WorldNews::Stored(ticket));
                }
            }
            Packet::Message { consumer, index } => self.arrive_at_reader(&consumer, index),
            Packet::Read { consumer, delivery } => {
                if let Some(consumer) = self.consumers.get_mut(&consumer)
                    && let Ok(index) = usize::try_from(delivery.0)
                {
                    consumer.unanswered.remove(&index);
                }
            }
            Packet::Passing(message) => {
                self.arrive_at_place(message.goes_to(), &ZoneNews::Passing(message));
            }
            Packet::MustArrive { ticket, message } => self.arrive_at_place(
                Place::Zone(message.edge().to),
                &ZoneNews::MustArrive {
                    delivery: Delivery(ticket.0),
                    message,
                },
            ),
            Packet::Arrived(ticket) => {
                for desk in self.zone_desks.values_mut() {
                    if desk.outbox.remove(&ticket).is_some() {
                        desk.news.push_back(ZoneNews::Acknowledged(ticket));
                    }
                }
            }
        }
    }

    fn arrive_at_reader(&mut self, consumer: &ConsumerKey, index: usize) {
        let Some(consumer) = self.consumers.get_mut(consumer) else {
            return;
        };
        let (Some(desk), Some(stored)) = (
            self.world_desks.get_mut(&consumer.desk),
            self.stream.get(index),
        ) else {
            return;
        };
        desk.news.push_back(
            match WorldMessage::decode(&stored.subject, &stored.payload, stored.at) {
                Ok(message) => WorldNews::Message {
                    delivery: Delivery(index as u64),
                    message,
                },
                Err(reason) => {
                    consumer.unanswered.remove(&index);
                    WorldNews::Refused {
                        subject: stored.subject.clone(),
                        reason,
                    }
                }
            },
        );
    }

    fn arrive_at_place(&mut self, place: Place, news: &ZoneNews) {
        for desk in self.zone_desks.values_mut() {
            if desk.place == place {
                desk.news.push_back(news.clone());
            }
        }
    }

    fn resend(&mut self) {
        let (round, next_try) = (self.round, self.next_try());
        let mut packets = Vec::new();
        for (&id, desk) in &mut self.world_desks {
            for (&ticket, sending) in &mut desk.outbox {
                if sending.next_try <= round {
                    sending.next_try = next_try;
                    packets.push(Packet::Publish {
                        desk: id,
                        ticket,
                        publication: sending.what.clone(),
                    });
                }
            }
        }
        for desk in self.zone_desks.values_mut() {
            for (&ticket, sending) in &mut desk.outbox {
                if sending.next_try <= round {
                    sending.next_try = next_try;
                    packets.push(Packet::MustArrive {
                        ticket,
                        message: sending.what.clone(),
                    });
                }
            }
        }
        for (key, consumer) in &mut self.consumers {
            while consumer.unanswered.len() < consumer.most_unanswered
                && let Some(stored) = self.stream.get(consumer.next)
            {
                if consumer
                    .filters
                    .iter()
                    .any(|filter| filter.matches(&stored.subject))
                {
                    consumer.unanswered.insert(consumer.next, round);
                }
                consumer.next += 1;
            }
            if !self.world_desks.contains_key(&consumer.desk) {
                continue;
            }
            for (&index, due) in &mut consumer.unanswered {
                if *due <= round {
                    *due = next_try;
                    packets.push(Packet::Message {
                        consumer: key.clone(),
                        index,
                    });
                }
            }
        }
        for packet in packets {
            self.transmit(&packet);
        }
    }

    fn answer_catch_ups(&mut self) {
        for desk in self.world_desks.values_mut() {
            let consumers = &self.consumers;
            let read = |catch_up: &mut CatchUp| {
                consumers.get(&catch_up.consumer).is_none_or(|consumer| {
                    consumer.unanswered.range(..catch_up.held).next().is_none()
                })
            };
            for catch_up in desk.catch_ups.extract_if(.., read) {
                desk.news.push_back(WorldNews::CaughtUp(catch_up.caught_up));
            }
        }
    }
}

/// `SplitMix64`: small, and the same everywhere.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn up_to(&mut self, most: u64) -> u64 {
        self.next() % (most + 1)
    }

    fn percent(&mut self, percent: u8) -> bool {
        self.next() % 100 < u64::from(percent)
    }
}
