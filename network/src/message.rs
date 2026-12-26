use worldsim_core::{Board, EntityId, EntityState, Motion, ShotNumber, Shots, Tick, Wish};

/// The version that a [`FromClient::Hello`] carries. A gateway refuses any other.
pub const VERSION: u32 = 5;

/// One connection of one entity. Each new connection has a higher number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectionId(pub u64);

/// Secret and unguessable. It proves that a packet comes from the client that it was given to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Session(pub u64);

/// The number of an input packet. A later packet has a higher one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sequence(pub u32);

/// A player to a gateway.
#[expect(
    clippy::large_enum_variant,
    reason = "almost all are inputs, and each one lives for a moment"
)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FromClient {
    /// Asks for a session. The client sends it again until it has an answer, with the same nonce, so a gateway gives
    /// the same address and nonce the same session.
    Hello {
        version: u32,
        nonce: u64,
        entity: EntityId,
        /// From the [`ToClient::Challenge`]. It proves that the client receives at its address.
        cookie: Option<u64>,
    },
    Input {
        session: Session,
        sequence: Sequence,
        /// The newest tick on screen when the packet left.
        seen: Tick,
        wish: Wish,
        /// Every shot without an answer.
        shots: Shots,
        /// The ride that the player wants to be in.
        board: Option<Board>,
        /// Where the player has driven that ride.
        motion: Option<Motion>,
    },
    Bye {
        session: Session,
    },
}

/// A gateway to a player.
#[derive(Clone, Debug, PartialEq)]
pub enum ToClient {
    /// The gateway keeps nothing about an address before the address sends the cookie back.
    Challenge {
        nonce: u64,
        cookie: u64,
    },
    Welcome {
        nonce: u64,
        session: Session,
    },
    Refused {
        nonce: u64,
        reason: Refusal,
    },
    /// As many datagrams as it takes, each with its share of the entities, in the order given.
    State {
        tick: Tick,
        /// The newest input of this client that the zone has applied.
        applied: Option<Sequence>,
        /// The last shot of the player's entity that the zone has answered, whatever connection it came through. A shot
        /// that the rules forbid is answered too.
        shot: ShotNumber,
        /// The tick at which the zone last decided where the ride that this client drives is. `None` if it drives
        /// nothing.
        placed: Option<Tick>,
        entities: Vec<EntityState>,
    },
    /// Nothing to show, but the gateway lives.
    Alive,
    /// The gateway does not know this session. Say hello again.
    Gone {
        session: Session,
    },
    /// A later connection controls the entity. The gateway says so to every input of an earlier one, once the later
    /// one has sent input, never for its hello alone: a hello that arrives late must not put out the client that plays.
    Replaced {
        session: Session,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Version,
    Full,
}

/// A gateway to a zone server.
#[derive(Clone, Debug, PartialEq)]
pub enum ToZone {
    /// Asks for the states. Repeated: the zone server forgets a gateway after a few seconds without it.
    Listen,
    /// Of many players, in the order given, in as many datagrams as it takes. To send and to receive a datagram costs
    /// a server more than what it does with one input.
    Inputs(Vec<ZoneInput>),
}

/// What a gateway passes on of [`FromClient::Input`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneInput {
    pub entity: EntityId,
    pub connection: ConnectionId,
    pub sequence: Sequence,
    pub seen: Tick,
    pub wish: Wish,
    pub shots: Shots,
    pub board: Option<Board>,
    pub motion: Option<Motion>,
}

/// A zone server to a gateway.
#[derive(Clone, Debug, PartialEq)]
pub enum FromZone {
    /// As many datagrams as it takes, each with its share of the entities, in the order given.
    States { tick: Tick, states: Vec<ZoneEntity> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneEntity {
    pub state: EntityState,
    /// `None` for an entity with no player.
    pub controlled: Option<Controlled>,
}

/// What the zone has taken from the player of an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Controlled {
    pub connection: ConnectionId,
    /// The newest input applied.
    pub sequence: Sequence,
    /// The last shot answered.
    pub shot: ShotNumber,
    /// The tick at which the zone last decided where the ride of the player is, if it drives one.
    pub placed: Option<Tick>,
}
