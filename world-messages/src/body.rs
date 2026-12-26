//! What goes in the body of the events and the intentions about characters, whatever the universe.

use prost::Message;

use crate::{CharacterId, Invalid, Position, Timestamp, message::proto};

/// How an entity was when it was last seen. The kind, the stance and the look are numbers of the universe, which a
/// module only compares and passes on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sighting {
    pub kind: u16,
    pub stance: u16,
    pub look: u16,
    pub position: Position,
    /// Radians from the east, counterclockwise.
    pub heading: f32,
    pub seen_at: Timestamp,
}

/// The body of an event that a character causes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub character: CharacterId,
    /// Who it is about, if anyone.
    pub sighting: Option<Sighting>,
}

/// The body of an intention that sends a character on an errand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Errand {
    pub sighting: Sighting,
    /// How far around the sighting, in meters.
    pub radius: f32,
}

impl Report {
    pub fn encode(&self) -> Vec<u8> {
        proto::Report {
            character: self.character.0,
            sighting: self.sighting.map(Into::into),
        }
        .encode_to_vec()
    }

    pub fn decode(body: &[u8]) -> Result<Self, Invalid> {
        let report = proto::Report::decode(body)?;
        Ok(Self {
            character: CharacterId(report.character),
            sighting: report.sighting.map(TryInto::try_into).transpose()?,
        })
    }
}

impl Errand {
    pub fn encode(&self) -> Vec<u8> {
        proto::Errand {
            sighting: Some(self.sighting.into()),
            radius: self.radius,
        }
        .encode_to_vec()
    }

    pub fn decode(body: &[u8]) -> Result<Self, Invalid> {
        let errand = proto::Errand::decode(body)?;
        if !(errand.radius.is_finite() && errand.radius >= 0.0) {
            return Err(Invalid::Number("radius"));
        }
        Ok(Self {
            sighting: errand
                .sighting
                .ok_or(Invalid::Missing("sighting"))?
                .try_into()?,
            radius: errand.radius,
        })
    }
}

impl From<Sighting> for proto::Sighting {
    fn from(sighting: Sighting) -> Self {
        Self {
            kind: sighting.kind.into(),
            stance: sighting.stance.into(),
            look: sighting.look.into(),
            position: Some(sighting.position.into()),
            heading: sighting.heading,
            seen_at_ms: sighting.seen_at.0,
        }
    }
}

impl TryFrom<proto::Sighting> for Sighting {
    type Error = Invalid;

    fn try_from(sighting: proto::Sighting) -> Result<Self, Invalid> {
        let number = |value: u32, field| u16::try_from(value).map_err(|_| Invalid::Number(field));
        if !sighting.heading.is_finite() {
            return Err(Invalid::Number("heading"));
        }
        Ok(Self {
            kind: number(sighting.kind, "kind")?,
            stance: number(sighting.stance, "stance")?,
            look: number(sighting.look, "look")?,
            position: sighting
                .position
                .ok_or(Invalid::Missing("position"))?
                .try_into()?,
            heading: sighting.heading,
            seen_at: Timestamp(sighting.seen_at_ms),
        })
    }
}
