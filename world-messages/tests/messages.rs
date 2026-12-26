//! What crosses the bus: every valid message survives the trip, and nothing else gets in.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::time::Duration;

use prost::Message;
use worldsim_world_messages::{
    CLOCK_GAP, CharacterId, Duty, Ending, Event, EventId, EventType, Intention, IntentionId,
    IntentionType, Invalid, Lifetime, MARGIN, Name, Outcome, Position, Timestamp, WorldMessage,
};

const STORED_AT: Timestamp = Timestamp(2_000);

fn name(name: &str) -> Name {
    Name::new(name).unwrap()
}

fn event() -> WorldMessage {
    WorldMessage::Event(Event {
        id: EventId(7),
        event_type: EventType::new("turf_changed").unwrap(),
        about: name("group-7"),
        position: Position::new(1.5, -2.0, 0.0).unwrap(),
        body: vec![1, 2, 3],
    })
}

fn intention() -> WorldMessage {
    WorldMessage::Intention(Intention {
        id: IntentionId(u128::MAX - 1),
        module: name("module-a"),
        intention_type: IntentionType {
            name: name("hold"),
            lifetime: Lifetime::new(Duration::from_secs(60)).unwrap(),
        },
        about: name("group-7"),
        character: CharacterId(0),
        sent_at: Timestamp(1_000),
        body: Vec::new(),
    })
}

fn outcome(ending: Ending) -> WorldMessage {
    WorldMessage::Outcome(Outcome {
        intention: IntentionId(9),
        about: name("group-7"),
        ending,
    })
}

#[test]
fn a_message_survives_the_trip() {
    let cases = [
        (event(), "world.turf_changed.group-7"),
        (intention(), "world.intent.group-7"),
        (outcome(Ending::Done), "world.outcome.group-7"),
        (outcome(Ending::Failed), "world.outcome.group-7"),
        (outcome(Ending::Expired), "world.outcome.group-7"),
    ];
    for (message, subject) in cases {
        assert_eq!(message.subject(), subject);
        assert_eq!(
            WorldMessage::decode(subject, &message.encode(), STORED_AT),
            Ok(message)
        );
    }
}

/// The messages as another program would write them, with the field numbers of `world.proto`.
mod raw {
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Position {
        #[prost(float, tag = "1")]
        pub x: f32,
        #[prost(float, tag = "2")]
        pub y: f32,
        #[prost(float, tag = "3")]
        pub z: f32,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Event {
        #[prost(bytes = "vec", tag = "1")]
        pub id: Vec<u8>,
        #[prost(message, optional, tag = "2")]
        pub position: Option<Position>,
        #[prost(bytes = "vec", tag = "3")]
        pub body: Vec<u8>,
        /// A field that a later version could add.
        #[prost(string, tag = "100")]
        pub later: String,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Intention {
        #[prost(bytes = "vec", tag = "1")]
        pub id: Vec<u8>,
        #[prost(string, tag = "2")]
        pub module: String,
        #[prost(string, tag = "3")]
        pub kind: String,
        #[prost(uint64, tag = "4")]
        pub lifetime_ms: u64,
        #[prost(uint64, tag = "5")]
        pub sent_at_ms: u64,
        #[prost(uint64, optional, tag = "6")]
        pub character: Option<u64>,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Outcome {
        #[prost(bytes = "vec", tag = "1")]
        pub intention: Vec<u8>,
        #[prost(int32, tag = "2")]
        pub ending: i32,
    }
}

fn raw_event() -> raw::Event {
    raw::Event {
        id: vec![0; 16],
        position: Some(raw::Position::default()),
        ..Default::default()
    }
}

fn raw_intention() -> raw::Intention {
    raw::Intention {
        id: vec![0; 16],
        module: "module-a".to_owned(),
        kind: "hold".to_owned(),
        lifetime_ms: 60_000,
        sent_at_ms: 1_000,
        character: Some(3),
    }
}

fn decode(subject: &str, message: &impl Message) -> Result<WorldMessage, Invalid> {
    WorldMessage::decode(subject, &message.encode_to_vec(), STORED_AT)
}

#[test]
fn a_field_added_later_does_not_disturb_an_older_program() {
    let newer = raw::Event {
        later: "new".to_owned(),
        ..raw_event()
    };
    assert_eq!(
        decode("world.moved.group-7", &newer),
        decode("world.moved.group-7", &raw_event())
    );
    assert!(decode("world.moved.group-7", &newer).is_ok());
}

#[test]
fn an_event_without_a_real_position_is_refused() {
    let without = raw::Event {
        position: None,
        ..raw_event()
    };
    assert_eq!(
        decode("world.moved.group-7", &without),
        Err(Invalid::Missing("position"))
    );
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let nowhere = raw::Event {
            position: Some(raw::Position {
                y: bad,
                ..Default::default()
            }),
            ..raw_event()
        };
        assert!(matches!(
            decode("world.moved.group-7", &nowhere),
            Err(Invalid::Position(_))
        ));
    }
}

#[test]
fn a_type_of_intention_without_a_lifetime_is_refused() {
    assert!(Lifetime::new(Duration::ZERO).is_err());
    assert!(
        Lifetime::new(MARGIN).is_err(),
        "the zones would have no time"
    );
    assert!(Lifetime::new(MARGIN + Duration::from_micros(999)).is_err());
    assert!(Lifetime::new(MARGIN + Duration::from_millis(1)).is_ok());
    assert!(Lifetime::new(Lifetime::MAX).is_ok());
    assert!(Lifetime::new(Lifetime::MAX + Duration::from_millis(1)).is_err());

    for lifetime_ms in [0, 10 * 60 * 1000 + 1, u64::MAX] {
        let intention = raw::Intention {
            lifetime_ms,
            ..raw_intention()
        };
        assert!(matches!(
            decode("world.intent.group-7", &intention),
            Err(Invalid::Lifetime(_))
        ));
    }
}

#[test]
fn the_type_sets_the_deadline() {
    let Ok(WorldMessage::Intention(intention)) = decode("world.intent.group-7", &raw_intention())
    else {
        panic!("a valid intention is refused");
    };
    assert_eq!(intention.deadline(), Timestamp(61_000));
    let duties = [45_999, 46_000, 60_999, 61_000, u64::MAX];
    assert_eq!(
        duties.map(|clock| intention.duty_at(Timestamp(clock))),
        [
            Duty::CarryOut,
            Duty::Expire,
            Duty::Expire,
            Duty::Drop,
            Duty::Drop
        ]
    );
    assert_eq!(intention.end_forgotten_at(), Timestamp(76_000));
}

/// Whatever the clock of the module says, nothing stays open for longer than the longest lifetime (rule 14).
#[test]
fn an_intention_from_a_clock_that_runs_ahead_is_refused() {
    let sent_at = |sent_at| {
        let intention = raw::Intention {
            sent_at_ms: sent_at,
            ..raw_intention()
        };
        decode("world.intent.group-7", &intention)
    };
    let latest = STORED_AT.after(CLOCK_GAP);
    assert!(sent_at(0).is_ok());
    assert!(sent_at(latest.0).is_ok());
    for wrong in [latest.0 + 1, u64::MAX] {
        assert_eq!(
            sent_at(wrong),
            Err(Invalid::WrongClock {
                sent_at: Timestamp(wrong),
                stored_at: STORED_AT
            })
        );
    }
}

#[test]
fn an_intention_names_its_module_its_type_and_its_character() {
    let intent = |intention| decode("world.intent.group-7", &intention);
    assert!(intent(raw_intention()).is_ok());
    assert!(matches!(
        intent(raw::Intention {
            module: String::new(),
            ..raw_intention()
        }),
        Err(Invalid::Name(_))
    ));
    assert!(matches!(
        intent(raw::Intention {
            kind: String::new(),
            ..raw_intention()
        }),
        Err(Invalid::Name(_))
    ));
    assert_eq!(
        intent(raw::Intention {
            character: None,
            ..raw_intention()
        }),
        Err(Invalid::Missing("character"))
    );
}

#[test]
fn an_outcome_is_done_failed_or_expired() {
    let ending = |ending| {
        let outcome = raw::Outcome {
            intention: vec![0; 16],
            ending,
        };
        match decode("world.outcome.group-7", &outcome) {
            Ok(WorldMessage::Outcome(outcome)) => Some(outcome.ending),
            _ => None,
        }
    };
    assert_eq!(
        [0, 1, 2, 3, 4, -1].map(ending),
        [
            None,
            Some(Ending::Done),
            Some(Ending::Failed),
            Some(Ending::Expired),
            None,
            None
        ]
    );
}

#[test]
fn an_id_has_16_bytes() {
    for len in [0, 15, 17] {
        let event = raw::Event {
            id: vec![0; len],
            ..raw_event()
        };
        assert_eq!(decode("world.moved.group-7", &event), Err(Invalid::Id(len)));
    }
}

#[test]
fn a_subject_is_world_type_about() {
    let payload = raw_event().encode_to_vec();
    assert!(WorldMessage::decode("world.moved.group-7", &payload, STORED_AT).is_ok());
    for subject in [
        "",
        "world",
        "world.moved",
        "world.moved.group-7.extra",
        "edge.moved.group-7",
        "world.*.group-7",
        "world.moved.>",
        "world..group-7",
        "world.Moved.group-7",
        "world.moved.group 7",
    ] {
        assert!(
            WorldMessage::decode(subject, &payload, STORED_AT).is_err(),
            "{subject}"
        );
    }
}

#[test]
fn an_event_type_cannot_pass_for_an_intention_or_an_outcome() {
    assert!(EventType::new("intent").is_err());
    assert!(EventType::new("outcome").is_err());
}

/// Every message with any one byte replaced by any other either is refused or reads as a valid message.
#[test]
fn a_damaged_message_never_becomes_an_invalid_value() {
    let mut refused = 0;
    for message in [event(), intention(), outcome(Ending::Done)] {
        let subject = message.subject();
        let payload = message.encode();
        for index in 0..payload.len() {
            for byte in 0..=u8::MAX {
                let mut damaged = payload.clone();
                damaged[index] = byte;
                match WorldMessage::decode(&subject, &damaged, STORED_AT) {
                    Ok(read) => {
                        assert_eq!(
                            WorldMessage::decode(&subject, &read.encode(), STORED_AT),
                            Ok(read)
                        );
                    }
                    Err(_) => refused += 1,
                }
            }
        }
    }
    assert!(refused > 0);
}

#[test]
fn copies_share_a_key_and_two_messages_do_not() {
    let messages = [
        event(),
        intention(),
        outcome(Ending::Done),
        outcome(Ending::Expired),
    ];
    for (i, a) in messages.iter().enumerate() {
        for (j, b) in messages.iter().enumerate() {
            assert_eq!(a.key() == b.key(), i == j);
        }
    }
}
