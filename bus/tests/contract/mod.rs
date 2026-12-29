//! What every bus promises. Each function is one promise, and each bus runs them all.
//!
//! A message may come twice, late, or after a newer one, so no test here may count on the opposite.

use std::{collections::BTreeSet, time::Duration};

use worldsim_bus::{Edge, MustArrive, Passing, Place, Reader, WorldBus, ZoneBus, ZoneNews};
use worldsim_core::ZoneId;
use worldsim_world_messages::{
    CLOCK_GAP, CharacterId, Delivery, Ending, Event, EventId, EventType, Filter, Intention,
    IntentionId, IntentionType, Invalid, Lifetime, MAX_MESSAGE, Name, Outcome, Position, Ticket,
    Timestamp, TooLarge, WorldMessage, WorldNews,
};

/// How much time one `pass` is worth on every bench.
pub const TICK: Duration = Duration::from_millis(10);

/// One bus, with the means to start programs on it and to let time pass.
pub trait Bench {
    fn world(&mut self, reader: Reader, filters: &[Filter]) -> Box<dyn WorldBus>;
    fn zone(&mut self, place: Place) -> Box<dyn ZoneBus>;
    /// Stores these bytes as they are.
    fn inject(&mut self, subject: &str, payload: &[u8]);
    fn now(&self) -> Timestamp;
    /// Lets a little time pass.
    fn pass(&mut self);
    /// How many times to call `pass` before nothing more is expected.
    fn long(&self) -> usize;
}

/// Gives the list of promises to the macro `$run`, which defines one test for each.
macro_rules! each_promise {
    ($run:ident) => {
        $run! {
            a_message_reaches_every_reader_that_listens_to_it,
            overlapping_filters_change_nothing,
            a_reader_without_filters_hears_nothing,
            a_message_comes_again_until_it_is_acknowledged,
            a_module_that_answers_nothing_gets_100_messages,
            a_module_picks_up_where_it_stopped,
            a_zone_server_reads_recent_messages_again,
            catching_up_means_that_everything_is_acknowledged,
            a_module_can_ask_to_catch_up_on_each_turn,
            a_stored_message_survives_its_sender,
            an_invalid_message_is_refused_and_blocks_nothing,
            an_intention_from_a_wrong_clock_is_refused,
            a_message_that_is_too_large_is_refused,
            a_handover_is_sent_until_it_is_acknowledged,
            a_handover_waits_for_a_server_that_is_not_there_yet,
            giving_up_stops_the_sending,
            ghosts_and_loads_reach_their_place,
            a_zone_only_hears_what_goes_to_it,
        }
    };
}
pub(crate) use each_promise;

pub fn name(name: &str) -> Name {
    Name::new(name).unwrap()
}

fn event_type(name: &str) -> EventType {
    EventType::new(name).unwrap()
}

fn event(id: u128, message_type: &str, about: &str) -> WorldMessage {
    WorldMessage::Event(Event {
        id: EventId(id),
        event_type: event_type(message_type),
        about: name(about),
        position: Position::new(1.0, 2.0, 3.0).unwrap(),
        body: vec![7],
    })
}

fn outcome(id: u128, about: &str) -> WorldMessage {
    WorldMessage::Outcome(Outcome {
        intention: IntentionId(id),
        about: name(about),
        ending: Ending::Done,
    })
}

fn writer(bench: &mut dyn Bench) -> Box<dyn WorldBus> {
    bench.world(Reader::Resume(name("writer")), &[])
}

/// Every subject of the branch.
fn everything() -> [Filter; 1] {
    [Filter::default()]
}

/// Lets time pass until `step` returns something.
fn wait_for<T>(bench: &mut dyn Bench, what: &str, mut step: impl FnMut() -> Option<T>) -> T {
    for _ in 0..20 * bench.long() {
        if let Some(found) = step() {
            return found;
        }
        bench.pass();
    }
    panic!("waited too long for {what}");
}

fn settle(bench: &mut dyn Bench) {
    for _ in 0..bench.long() {
        bench.pass();
    }
}

fn publish(bench: &mut dyn Bench, bus: &mut dyn WorldBus, message: &WorldMessage) {
    let ticket = bus.publish(message).unwrap();
    wait_for(bench, "the message to be stored", || {
        std::iter::from_fn(|| bus.receive()).find(|news| *news == WorldNews::Stored(ticket))
    });
}

fn next_message(bench: &mut dyn Bench, bus: &mut dyn WorldBus) -> (Delivery, WorldMessage) {
    wait_for(bench, "a message", || {
        std::iter::from_fn(|| bus.receive()).find_map(|news| match news {
            WorldNews::Message { delivery, message } => Some((delivery, message)),
            WorldNews::Stored(_) | WorldNews::CaughtUp(_) | WorldNews::Refused { .. } => None,
        })
    })
}

/// Acknowledges everything that comes until nothing does, and returns it without the repetitions.
fn drain(bench: &mut dyn Bench, bus: &mut dyn WorldBus) -> Vec<WorldMessage> {
    let mut found: Vec<WorldMessage> = Vec::new();
    let mut quiet = 0;
    for pass in 0.. {
        assert!(pass < 20 * bench.long(), "messages never stop coming");
        if quiet == bench.long() {
            break;
        }
        quiet += 1;
        while let Some(news) = bus.receive() {
            if let WorldNews::Message { delivery, message } = news {
                quiet = 0;
                bus.acknowledge(delivery);
                if !found.contains(&message) {
                    found.push(message);
                }
            }
        }
        bench.pass();
    }
    found.sort_by_key(WorldMessage::key);
    found
}

pub fn a_message_reaches_every_reader_that_listens_to_it(bench: &mut dyn Bench) {
    let mut by_type = bench.world(
        Reader::Resume(name("by-type")),
        &[Filter::events(&event_type("moved"))],
    );
    let mut by_story = bench.world(
        Reader::Resume(name("by-story")),
        &[Filter::default().about(name("group-1"))],
    );
    let mut by_both = bench.world(
        Reader::Resume(name("by-both")),
        &[
            Filter::events(&event_type("moved")).about(name("group-2")),
            Filter::outcomes(),
        ],
    );
    let messages = [
        event(1, "moved", "group-1"),
        event(2, "moved", "group-2"),
        event(3, "stopped", "group-1"),
        event(4, "stopped", "group-2"),
        outcome(5, "group-1"),
    ];
    let mut writer = writer(bench);
    for message in &messages {
        publish(bench, &mut *writer, message);
    }
    let [moved_1, moved_2, stopped_1, _, outcome_1] = messages;
    assert_eq!(
        drain(bench, &mut *by_type),
        [moved_1.clone(), moved_2.clone()]
    );
    assert_eq!(
        drain(bench, &mut *by_story),
        [moved_1, stopped_1, outcome_1.clone()]
    );
    assert_eq!(drain(bench, &mut *by_both), [moved_2, outcome_1]);
}

pub fn overlapping_filters_change_nothing(bench: &mut dyn Bench) {
    let mut reader = bench.world(
        Reader::Resume(name("reader")),
        &[
            Filter::events(&event_type("moved")).about(name("group-2")),
            Filter::events(&event_type("moved")),
            Filter::default().about(name("group-1")),
            Filter::events(&event_type("moved")).about(name("group-1")),
        ],
    );
    let messages = [
        event(1, "moved", "group-1"),
        event(2, "moved", "group-2"),
        event(3, "stopped", "group-1"),
        event(4, "stopped", "group-2"),
    ];
    let mut writer = writer(bench);
    for message in &messages {
        publish(bench, &mut *writer, message);
    }
    assert_eq!(drain(bench, &mut *reader), messages[..3]);
}

pub fn a_reader_without_filters_hears_nothing(bench: &mut dyn Bench) {
    let mut deaf = bench.world(Reader::Resume(name("deaf")), &[]);
    let mut writer = writer(bench);
    publish(bench, &mut *writer, &event(1, "moved", "group-1"));
    assert_eq!(drain(bench, &mut *deaf), []);
    let now = bench.now();
    deaf.catch_up(now);
    wait_for(bench, "the reader to be caught up", || deaf.receive());
}

pub fn a_message_comes_again_until_it_is_acknowledged(bench: &mut dyn Bench) {
    let mut reader = bench.world(Reader::Resume(name("reader")), &everything());
    let message = event(1, "moved", "group-1");
    let mut writer = writer(bench);
    publish(bench, &mut *writer, &message);

    for _ in 0..3 {
        assert_eq!(next_message(bench, &mut *reader).1, message);
    }
    drain(bench, &mut *reader);
    settle(bench);
    assert_eq!(reader.receive(), None);
}

pub fn a_module_that_answers_nothing_gets_100_messages(bench: &mut dyn Bench) {
    let mut writer = writer(bench);
    let messages: Vec<WorldMessage> = (0..120).map(|id| event(id, "moved", "group-1")).collect();
    let mut tickets: Vec<Ticket> = messages
        .iter()
        .map(|message| writer.publish(message).unwrap())
        .collect();
    wait_for(bench, "the messages to be stored", || {
        while let Some(news) = writer.receive() {
            tickets.retain(|ticket| news != WorldNews::Stored(*ticket));
        }
        tickets.is_empty().then_some(())
    });

    let mut module = bench.world(Reader::Resume(name("module")), &everything());
    let now = bench.now();
    module.catch_up(now);
    let mut unanswered = BTreeSet::new();
    for _ in 0..2 * bench.long() {
        while let Some(news) = module.receive() {
            if let WorldNews::Message { delivery, .. } = news {
                unanswered.insert(delivery);
            }
        }
        bench.pass();
    }
    assert_eq!(unanswered.len(), 100);

    let mut answered = BTreeSet::new();
    wait_for(bench, "the module to be caught up", || {
        for delivery in std::mem::take(&mut unanswered) {
            module.acknowledge(delivery);
            answered.insert(delivery);
        }
        while let Some(news) = module.receive() {
            match news {
                WorldNews::Message { delivery, .. } => _ = unanswered.insert(delivery),
                WorldNews::CaughtUp(_) => return Some(()),
                WorldNews::Stored(_) | WorldNews::Refused { .. } => {}
            }
        }
        None
    });
    assert_eq!(answered.len(), messages.len());
}

pub fn a_module_picks_up_where_it_stopped(bench: &mut dyn Bench) {
    let start = |bench: &mut dyn Bench| bench.world(Reader::Resume(name("module")), &everything());
    let [dealt_with, unanswered, while_down] = [1, 2, 3].map(|id| event(id, "moved", "group-1"));
    let mut writer = writer(bench);

    let mut module = start(bench);
    publish(bench, &mut *writer, &dealt_with);
    assert_eq!(drain(bench, &mut *module), [dealt_with]);
    publish(bench, &mut *writer, &unanswered);
    assert_eq!(next_message(bench, &mut *module).1, unanswered);
    drop(module);
    publish(bench, &mut *writer, &while_down);

    let mut module = start(bench);
    assert_eq!(drain(bench, &mut *module), [unanswered, while_down]);
}

pub fn a_zone_server_reads_recent_messages_again(bench: &mut dyn Bench) {
    let mut writer = writer(bench);
    publish(bench, &mut *writer, &event(1, "moved", "group-1"));
    settle(bench);
    let since = bench.now();
    settle(bench);
    let recent = event(2, "moved", "group-1");
    publish(bench, &mut *writer, &recent);

    for _ in 0..2 {
        let mut server = bench.world(Reader::Since(since), &everything());
        assert_eq!(drain(bench, &mut *server), std::slice::from_ref(&recent));
    }
}

pub fn catching_up_means_that_everything_is_acknowledged(bench: &mut dyn Bench) {
    let mut writer = writer(bench);
    let messages = [1, 2, 3].map(|id| event(id, "moved", "group-1"));
    for message in &messages {
        publish(bench, &mut *writer, message);
    }

    let mut reader = bench.world(Reader::Resume(name("reader")), &everything());
    let asked_at = bench.now();
    reader.catch_up(asked_at);
    let mut unread = messages.to_vec();
    let mut unanswered = Vec::new();
    for _ in 0..bench.long() {
        while let Some(news) = reader.receive() {
            match news {
                WorldNews::Message { delivery, message } => {
                    unread.retain(|other| *other != message);
                    unanswered.push(delivery);
                }
                WorldNews::CaughtUp(_) => panic!("caught up with {unanswered:?} unanswered"),
                WorldNews::Stored(_) | WorldNews::Refused { .. } => {}
            }
        }
        bench.pass();
    }
    assert_eq!(unread, []);

    let caught_up = wait_for(bench, "the reader to be caught up", || {
        for delivery in unanswered.drain(..) {
            reader.acknowledge(delivery);
        }
        while let Some(news) = reader.receive() {
            match news {
                WorldNews::Message { delivery, .. } => unanswered.push(delivery),
                WorldNews::CaughtUp(caught_up) => return Some(caught_up),
                WorldNews::Stored(_) | WorldNews::Refused { .. } => {}
            }
        }
        None
    });
    assert_eq!(caught_up.asked_at, asked_at);
}

pub fn a_module_can_ask_to_catch_up_on_each_turn(bench: &mut dyn Bench) {
    let mut writer = writer(bench);
    publish(bench, &mut *writer, &event(1, "moved", "group-1"));
    let mut module = bench.world(Reader::Resume(name("module")), &everything());
    let (mut unanswered, _) = next_message(bench, &mut *module);

    let mut last_question = bench.now();
    for _ in 0..bench.long() {
        last_question = bench.now();
        module.catch_up(last_question);
        bench.pass();
        while let Some(news) = module.receive() {
            if let WorldNews::Message { delivery, .. } = news {
                unanswered = delivery;
            }
        }
    }
    module.acknowledge(unanswered);
    let mut answers = Vec::new();
    for _ in 0..2 * bench.long() {
        while let Some(news) = module.receive() {
            match news {
                WorldNews::Message { delivery, .. } => module.acknowledge(delivery),
                WorldNews::CaughtUp(caught_up) => answers.push(caught_up.asked_at),
                WorldNews::Stored(_) | WorldNews::Refused { .. } => {}
            }
        }
        bench.pass();
    }
    assert!(answers.len() <= 2, "{answers:?}");
    assert_eq!(answers.last(), Some(&last_question));
}

pub fn a_stored_message_survives_its_sender(bench: &mut dyn Bench) {
    let message = event(1, "moved", "group-1");
    let mut writer = writer(bench);
    publish(bench, &mut *writer, &message);
    drop(writer);
    let mut reader = bench.world(Reader::Resume(name("reader")), &everything());
    assert_eq!(drain(bench, &mut *reader), [message]);
}

pub fn an_invalid_message_is_refused_and_blocks_nothing(bench: &mut dyn Bench) {
    let mut readers = ["reader-1", "reader-2"]
        .map(|reader| bench.world(Reader::Resume(name(reader)), &everything()));
    bench.inject("world.moved.group-1", b"not a message");
    let valid = event(1, "moved", "group-1");
    let mut writer = writer(bench);
    publish(bench, &mut *writer, &valid);

    for reader in &mut readers {
        let mut refused = None;
        let mut read = None;
        wait_for(bench, "both messages", || {
            while let Some(news) = reader.receive() {
                match news {
                    WorldNews::Message { delivery, message } => {
                        reader.acknowledge(delivery);
                        read = Some(message);
                    }
                    WorldNews::Refused { subject, .. } => refused = Some(subject),
                    WorldNews::Stored(_) | WorldNews::CaughtUp(_) => {}
                }
            }
            (refused.is_some() && read.is_some()).then_some(())
        });
        assert_eq!(refused.as_deref(), Some("world.moved.group-1"));
        assert_eq!(read.as_ref(), Some(&valid));
        drain(bench, &mut **reader);
        settle(bench);
        assert_eq!(reader.receive(), None);
    }
}

pub fn an_intention_from_a_wrong_clock_is_refused(bench: &mut dyn Bench) {
    let mut reader = bench.world(Reader::Resume(name("reader")), &everything());
    let mut writer = writer(bench);
    let now = bench.now();
    let [valid, wrong] = [(1, now), (2, now.after(CLOCK_GAP * 2))].map(|(id, sent_at)| {
        WorldMessage::Intention(Intention {
            id: IntentionId(id),
            module: name("module-a"),
            intention_type: IntentionType {
                name: name("hold"),
                lifetime: Lifetime::new(Lifetime::MAX).unwrap(),
            },
            about: name("group-1"),
            character: CharacterId(1),
            sent_at,
            body: Vec::new(),
        })
    });
    publish(bench, &mut *writer, &wrong);
    publish(bench, &mut *writer, &valid);
    let reason = wait_for(bench, "the refusal", || match reader.receive()? {
        WorldNews::Refused { reason, .. } => Some(reason),
        WorldNews::Message { .. } | WorldNews::Stored(_) | WorldNews::CaughtUp(_) => None,
    });
    assert!(matches!(reason, Invalid::WrongClock { .. }), "{reason}");
    assert_eq!(drain(bench, &mut *reader), [valid]);
}

pub fn a_message_that_is_too_large_is_refused(bench: &mut dyn Bench) {
    let of_size = |size| Edge {
        payload: vec![1; size],
        ..edge(1, 2)
    };
    let mut receiver = bench.zone(Place::Zone(ZoneId(2)));
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    let too_large = Err(TooLarge(MAX_MESSAGE + 1));
    assert_eq!(
        sender.send(Passing::Ghosts(of_size(MAX_MESSAGE + 1))),
        too_large
    );
    assert_eq!(
        sender
            .send_until_acknowledged(MustArrive::Handover(of_size(MAX_MESSAGE + 1)))
            .map(|_| ()),
        too_large
    );
    sender
        .send_until_acknowledged(MustArrive::Handover(of_size(MAX_MESSAGE)))
        .unwrap();
    let (_, message) = next_arrival(bench, &mut *receiver);
    assert_eq!(message, MustArrive::Handover(of_size(MAX_MESSAGE)));

    let WorldMessage::Event(mut large) = event(1, "moved", "group-1") else {
        unreachable!("an event");
    };
    large.body = vec![1; MAX_MESSAGE];
    assert!(writer(bench).publish(&WorldMessage::Event(large)).is_err());
}

fn edge(from: u32, to: u32) -> Edge {
    Edge {
        from: ZoneId(from),
        to: ZoneId(to),
        payload: vec![1, 2, 3],
    }
}

fn next_arrival(bench: &mut dyn Bench, bus: &mut dyn ZoneBus) -> (Delivery, MustArrive) {
    wait_for(bench, "a message that must arrive", || {
        std::iter::from_fn(|| bus.receive()).find_map(|news| match news {
            ZoneNews::MustArrive { delivery, message } => Some((delivery, message)),
            ZoneNews::Passing(_) | ZoneNews::Acknowledged(_) => None,
        })
    })
}

/// The receiver acknowledges everything until the sender knows about each of `tickets`.
fn acknowledge_until_known(
    bench: &mut dyn Bench,
    receiver: &mut dyn ZoneBus,
    sender: &mut dyn ZoneBus,
    mut tickets: Vec<Ticket>,
) {
    wait_for(bench, "the acknowledgment", || {
        while let Some(news) = receiver.receive() {
            if let ZoneNews::MustArrive { delivery, .. } = news {
                receiver.acknowledge(delivery);
            }
        }
        while let Some(news) = sender.receive() {
            if let ZoneNews::Acknowledged(ticket) = news {
                tickets.retain(|other| *other != ticket);
            }
        }
        tickets.is_empty().then_some(())
    });
}

pub fn a_handover_is_sent_until_it_is_acknowledged(bench: &mut dyn Bench) {
    let mut receiver = bench.zone(Place::Zone(ZoneId(2)));
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    let mut tickets = Vec::new();
    for message in [
        MustArrive::Handover(edge(1, 2)),
        MustArrive::Hit(edge(1, 2)),
        MustArrive::Push(edge(1, 2)),
    ] {
        tickets.push(sender.send_until_acknowledged(message.clone()).unwrap());
        for _ in 0..3 {
            wait_for(bench, "the message to come again", || {
                std::iter::from_fn(|| receiver.receive()).find(|news| {
                    matches!(news, ZoneNews::MustArrive { message: found, .. } if *found == message)
                })
            });
        }
        assert_eq!(sender.receive(), None);
    }
    acknowledge_until_known(bench, &mut *receiver, &mut *sender, tickets);
    settle(bench);
    while receiver.receive().is_some() {}
    settle(bench);
    assert_eq!(receiver.receive(), None);
    assert_eq!(sender.receive(), None);
}

pub fn a_handover_waits_for_a_server_that_is_not_there_yet(bench: &mut dyn Bench) {
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    let message = MustArrive::Handover(edge(1, 2));
    let ticket = sender.send_until_acknowledged(message.clone()).unwrap();
    settle(bench);
    assert_eq!(sender.receive(), None);

    let mut receiver = bench.zone(Place::Zone(ZoneId(2)));
    let (delivery, found) = next_arrival(bench, &mut *receiver);
    assert_eq!(found, message);
    receiver.acknowledge(delivery);
    acknowledge_until_known(bench, &mut *receiver, &mut *sender, vec![ticket]);
}

pub fn giving_up_stops_the_sending(bench: &mut dyn Bench) {
    let mut receiver = bench.zone(Place::Zone(ZoneId(2)));
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    let ticket = sender
        .send_until_acknowledged(MustArrive::Handover(edge(1, 2)))
        .unwrap();
    next_arrival(bench, &mut *receiver);
    sender.give_up(ticket);
    settle(bench);
    while receiver.receive().is_some() {}
    settle(bench);
    assert_eq!(receiver.receive(), None);
}

pub fn ghosts_and_loads_reach_their_place(bench: &mut dyn Bench) {
    let load = Passing::Load {
        zone: ZoneId(1),
        payload: vec![9],
    };
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    for (place, message) in [
        (Place::Zone(ZoneId(2)), Passing::Ghosts(edge(1, 2))),
        (Place::Coordinator, load),
    ] {
        let mut receiver = bench.zone(place);
        let found = wait_for(bench, "a message that may be lost", || {
            sender.send(message.clone()).unwrap();
            receiver.receive()
        });
        assert_eq!(found, ZoneNews::Passing(message));
    }
}

pub fn a_zone_only_hears_what_goes_to_it(bench: &mut dyn Bench) {
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    let mut others = [
        Place::Zone(ZoneId(1)),
        Place::Zone(ZoneId(3)),
        Place::Zone(ZoneId(12)),
        Place::Coordinator,
    ]
    .map(|place| bench.zone(place));
    let mut receiver = bench.zone(Place::Zone(ZoneId(2)));
    for _ in 0..20 {
        sender.send(Passing::Ghosts(edge(1, 2))).unwrap();
        bench.pass();
    }
    sender
        .send_until_acknowledged(MustArrive::Hit(edge(1, 2)))
        .unwrap();
    next_arrival(bench, &mut *receiver);
    settle(bench);
    for other in &mut others {
        assert_eq!(other.receive(), None);
    }
}
