//! What a character was asked to do, on its way to another zone with it: `CarryAll` of `proofs/intention`.

use worldsim_core::Tick;
use worldsim_world_messages::{Intention, IntentionId, Name, Outcome, Timestamp, WorldMessage};

use crate::traveller::proto;

/// All that a zone knows of the intentions for one character, until each is forgotten.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Errands {
    pub(crate) taken: Vec<Taken>,
    /// By module.
    pub(crate) asked: Vec<Asked>,
}

/// An intention that a zone took for a character. If it comes again, it changes nothing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Taken {
    pub(crate) id: IntentionId,
    pub(crate) forgotten_at: Timestamp,
    /// `None` until it ends.
    pub(crate) outcome: Option<Outcome>,
}

/// What one module asks of the character.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asked {
    pub(crate) module: Name,
    /// When its newest intention was sent, and its ID.
    pub(crate) newest: (Timestamp, IntentionId),
    pub(crate) forgotten_at: Timestamp,
    /// The one without an outcome. With the tick at which the character stops, if it has it.
    pub(crate) job: Option<(Intention, Option<Tick>)>,
}

impl Errands {
    pub(crate) fn is_empty(&self) -> bool {
        self.taken.is_empty() && self.asked.is_empty()
    }

    pub(crate) fn to_proto(&self) -> proto::Errands {
        let taken = |taken: &Taken| proto::TakenIntention {
            id: taken.id.0.to_be_bytes().to_vec(),
            forgotten_at_ms: taken.forgotten_at.0,
            outcome: taken
                .outcome
                .clone()
                .map(|it| pack(&WorldMessage::Outcome(it))),
        };
        let asked = |asked: &Asked| proto::Asked {
            module: asked.module.to_string(),
            newest_sent_at_ms: asked.newest.0.0,
            newest: asked.newest.1.0.to_be_bytes().to_vec(),
            forgotten_at_ms: asked.forgotten_at.0,
            job: asked
                .job
                .as_ref()
                .map(|(intention, _)| pack(&WorldMessage::Intention(intention.clone()))),
            until: asked
                .job
                .as_ref()
                .and_then(|(_, until)| Some(until.as_ref()?.0)),
        };
        proto::Errands {
            taken: self.taken.iter().map(taken).collect(),
            asked: self.asked.iter().map(asked).collect(),
        }
    }

    pub(crate) fn from_proto(from: proto::Errands) -> Option<Self> {
        let taken = |from: proto::TakenIntention| {
            Some(Taken {
                id: id(&from.id)?,
                forgotten_at: Timestamp(from.forgotten_at_ms),
                outcome: match from.outcome.map(|it| unpack(&it)) {
                    None => None,
                    Some(Some(WorldMessage::Outcome(outcome))) => Some(outcome),
                    Some(_) => return None,
                },
            })
        };
        let asked = |from: proto::Asked| {
            Some(Asked {
                module: Name::new(from.module).ok()?,
                newest: (Timestamp(from.newest_sent_at_ms), id(&from.newest)?),
                forgotten_at: Timestamp(from.forgotten_at_ms),
                job: match from.job.map(|it| unpack(&it)) {
                    None => None,
                    Some(Some(WorldMessage::Intention(intention))) => {
                        Some((intention, from.until.map(Tick)))
                    }
                    Some(_) => return None,
                },
            })
        };
        Some(Self {
            taken: from.taken.into_iter().map(taken).collect::<Option<_>>()?,
            asked: from.asked.into_iter().map(asked).collect::<Option<_>>()?,
        })
    }
}

fn id(bytes: &[u8]) -> Option<IntentionId> {
    Some(IntentionId(u128::from_be_bytes(bytes.try_into().ok()?)))
}

fn pack(message: &WorldMessage) -> proto::OnTheBus {
    proto::OnTheBus {
        subject: message.subject(),
        payload: message.encode(),
    }
}

fn unpack(from: &proto::OnTheBus) -> Option<WorldMessage> {
    // The first zone has already compared its time with that of the bus.
    WorldMessage::decode(&from.subject, &from.payload, Timestamp(u64::MAX)).ok()
}
