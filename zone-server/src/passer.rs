//! What goes with a character from one zone to another, and into the store.

use prost::Message;
use worldsim_core::{EntityId, Health, Record, StanceId, Tick, Value, Vec3};
use worldsim_snapshots::Epoch;

use crate::{
    errands::Errands,
    hits::Taken,
    traveller::{from_point, proto, to_point},
};

/// All that a zone knows of a character.
#[derive(Clone, Debug, PartialEq)]
pub struct Passer {
    /// What the universe made it from.
    pub seed: u64,
    pub lived: Record,
    pub position: Vec3,
    pub velocity: Vec3,
    pub heading: f32,
    pub stance: StanceId,
    pub health: Health,
    /// The hits that it took from other zones. A kernel leaves it empty, and the border fills it in.
    pub taken: Taken,
    /// What modules asked of it. A kernel leaves this empty too.
    pub errands: Errands,
}

/// What changes zone by itself.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Goer {
    Character(Box<Passer>),
    /// One of the traffic, and the number of the server that it left.
    Ride(Record, u32),
}

impl Goer {
    /// Its record in the store.
    pub(crate) fn encode(&self) -> Vec<u8> {
        match self {
            Self::Character(passer) => passer.encode(),
            Self::Ride(saved, server) => ride_to_proto(saved, *server).encode_to_vec(),
        }
    }
}

fn ride_to_proto(saved: &Record, server: u32) -> proto::RideOfTraffic {
    proto::RideOfTraffic {
        saved: Some(from_record(saved)),
        server,
    }
}

/// A character or a ride on its way to another zone.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Crossing {
    pub(crate) entity: EntityId,
    pub(crate) epoch: Epoch,
    /// The last tick at which the zone before showed it.
    pub(crate) frozen_at: Tick,
    pub(crate) goer: Goer,
}

impl Crossing {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let (passer, ride) = match &self.goer {
            Goer::Character(passer) => (Some(passer.to_proto()), None),
            Goer::Ride(saved, server) => (None, Some(ride_to_proto(saved, *server))),
        };
        proto::Crossing {
            entity: self.entity.0,
            epoch: self.epoch.0,
            frozen_at: self.frozen_at.0,
            passer,
            ride,
        }
        .encode_to_vec()
    }

    /// `None` also for the handover of a player.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let from = proto::Crossing::decode(bytes).ok()?;
        Some(Self {
            entity: EntityId(from.entity),
            epoch: Epoch(from.epoch),
            frozen_at: Tick(from.frozen_at),
            goer: match (from.passer, from.ride) {
                (Some(passer), _) => Goer::Character(Box::new(Passer::from_proto(passer)?)),
                (None, Some(ride)) => Goer::Ride(to_record(ride.saved?)?, ride.server),
                (None, None) => return None,
            },
        })
    }
}

impl Passer {
    pub fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    /// `None` for bytes that say nothing that makes sense, and for those of a character that is no more, which are empty.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Self::from_proto(proto::Passer::decode(bytes).ok()?)
    }

    fn to_proto(&self) -> proto::Passer {
        proto::Passer {
            seed: self.seed,
            lived: Some(from_record(&self.lived)),
            position: Some(to_point(self.position)),
            velocity: Some(to_point(self.velocity)),
            heading: self.heading,
            stance: self.stance.0.into(),
            health: self.health.percent().into(),
            taken: self.taken.to_proto(),
            errands: (!self.errands.is_empty()).then(|| self.errands.to_proto()),
        }
    }

    fn from_proto(from: proto::Passer) -> Option<Self> {
        Some(Self {
            seed: from.seed,
            lived: to_record(from.lived?)?,
            position: from_point(from.position)?,
            velocity: from_point(from.velocity)?,
            heading: Some(from.heading).filter(|heading| heading.is_finite())?,
            stance: StanceId(from.stance.try_into().ok()?),
            health: Health::new(from.health.try_into().ok()?)?,
            taken: Taken::from_proto(from.taken),
            errands: Errands::from_proto(from.errands.unwrap_or_default())?,
        })
    }
}

fn from_record(record: &Record) -> proto::Record {
    let field = |(&number, value)| proto::Field {
        number,
        value: Some(from_value(value)),
    };
    proto::Record {
        fields: record.0.iter().map(field).collect(),
    }
}

fn from_value(value: &Value) -> proto::Value {
    use proto::value::Kind;
    proto::Value {
        kind: Some(match value {
            Value::Number(number) => Kind::Number(*number),
            Value::Real(real) => Kind::Real(*real),
            Value::Text(text) => Kind::Text(text.clone()),
            Value::List(list) => Kind::List(proto::List {
                values: list.iter().map(from_value).collect(),
            }),
            Value::Record(record) => Kind::Record(from_record(record)),
        }),
    }
}

fn to_record(from: proto::Record) -> Option<Record> {
    let field = |field: proto::Field| Some((field.number, to_value(field.value?)?));
    let fields: Option<_> = from.fields.into_iter().map(field).collect();
    fields.map(Record)
}

fn to_value(from: proto::Value) -> Option<Value> {
    use proto::value::Kind;
    Some(match from.kind? {
        Kind::Number(number) => Value::Number(number),
        Kind::Real(real) => Value::Real(real),
        Kind::Text(text) => Value::Text(text),
        Kind::List(list) => {
            let values: Option<_> = list.values.into_iter().map(to_value).collect();
            Value::List(values?)
        }
        Kind::Record(record) => Value::Record(to_record(record)?),
    })
}
