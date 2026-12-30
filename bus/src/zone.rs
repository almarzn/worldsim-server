use worldsim_core::ZoneId;
use worldsim_world_messages::{Delivery, Ticket, TooLarge};

/// The `edge` and `control` branches: one zone server, or the coordinator. A slow module never gets one.
///
/// No call waits (rule 9). Sending a [`MustArrive`] the way that can lose it does not compile.
pub trait ZoneBus {
    /// Sends once. It may be lost, repeated or late.
    fn send(&mut self, message: Passing) -> Result<(), TooLarge>;

    /// Sends again and again until the other side acknowledges. [`ZoneNews::Acknowledged`] then gives the ticket back.
    fn send_until_acknowledged(&mut self, message: MustArrive) -> Result<Ticket, TooLarge>;

    /// Stops sending, for example when the sender found out that it no longer owns the group.
    fn give_up(&mut self, ticket: Ticket);

    /// What happened since the last call, one thing at a time.
    fn receive(&mut self) -> Option<ZoneNews>;

    /// The message comes again until this call. Save what it brings first.
    fn acknowledge(&mut self, delivery: Delivery);
}

/// Who listens: each gets its own part of the traffic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Everything on the `edge` branch that goes to this zone.
    Zone(ZoneId),
    /// The load of every zone.
    Coordinator,
}

/// From one zone to its neighbor. The bus does not read the payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: ZoneId,
    pub to: ZoneId,
    pub payload: Vec<u8>,
}

/// Losing one is harmless, because a newer one follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Passing {
    /// `edge.state.<from>.<to>`
    Ghosts(Edge),
    /// `edge.lanes.<from>.<to>`
    Lanes(Edge),
    /// `control.load.<zone>`
    Load { zone: ZoneId, payload: Vec<u8> },
}

/// Losing one would lose an entity or a hit, or push only one of two rides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MustArrive {
    /// `edge.handover.<from>.<to>`
    Handover(Edge),
    /// `edge.hit.<from>.<to>`
    Hit(Edge),
    /// `edge.push.<from>.<to>`
    Push(Edge),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZoneNews {
    Passing(Passing),
    MustArrive {
        delivery: Delivery,
        message: MustArrive,
    },
    Acknowledged(Ticket),
}

impl Passing {
    pub(crate) fn subject(&self) -> String {
        match self {
            Self::Ghosts(edge) => format!("edge.state.{}.{}", edge.from.0, edge.to.0),
            Self::Lanes(edge) => format!("edge.lanes.{}.{}", edge.from.0, edge.to.0),
            Self::Load { zone, .. } => format!("control.load.{}", zone.0),
        }
    }

    pub(crate) fn payload(&self) -> &[u8] {
        match self {
            Self::Ghosts(edge) | Self::Lanes(edge) => &edge.payload,
            Self::Load { payload, .. } => payload,
        }
    }

    pub(crate) fn goes_to(&self) -> Place {
        match self {
            Self::Ghosts(edge) | Self::Lanes(edge) => Place::Zone(edge.to),
            Self::Load { .. } => Place::Coordinator,
        }
    }
}

impl MustArrive {
    pub(crate) fn subject(&self) -> String {
        let (kind, edge) = match self {
            Self::Handover(edge) => ("handover", edge),
            Self::Hit(edge) => ("hit", edge),
            Self::Push(edge) => ("push", edge),
        };
        format!("edge.{kind}.{}.{}", edge.from.0, edge.to.0)
    }

    pub(crate) fn edge(&self) -> &Edge {
        match self {
            Self::Handover(edge) | Self::Hit(edge) | Self::Push(edge) => edge,
        }
    }
}
