# worldsim-server architecture

## At a glance

worldsim-server is a multiplayer simulation server in Rust, for people who make MMO-type games. It runs an open world, aiming at 10,000 players, and the game shows it. A neutral core runs the world, and a swappable universe gives it its flavor. The first universe is modern urban.

- **The core** only knows entities, zones, paths, events and intentions.
- **The universe** brings weapons, vehicles, police and economy. A medieval one could take its place.
- **Zones** split the world between servers. Work starts with a single zone, and a dedicated task finds the best way to split it. A coordinator adjusts the zones, and the game keeps running if it dies.
- **Gateways** keep players connected while zones change around them.
- **Tests come first:** 10,000 bots on a real map, with measurements that block any regression.

## Overview

Whatever must react in milliseconds lives inside the zone server, in one program. Whatever can wait a second goes through the bus.

```mermaid
flowchart TB
  subgraph universe_slow[Universe: slow modules, react in seconds]
    economy[Economy] ~~~ gangs[Gang war] ~~~ police[Police] ~~~ nemesis[Nemesis]
  end
  bus[NATS bus]
  coordinator[Coordinator]
  subgraph zone[Zone server, one per zone, 20 ticks per second]
    core[Core: entities, AI, paths, collisions]
    fast[Universe: fast rules]
  end
  neighbor[Neighbor zone]
  gateways[Gateways]
  clients[Clients]
  mapping[(Game mapping)]
  bus -- events --> universe_slow
  universe_slow -- intentions --> bus
  zone -- events --> bus
  bus -- intentions --> zone
  coordinator <-- load, zone map --> bus
  neighbor <-- ghosts, handovers --> bus
  zone -- entity states --> gateways
  gateways -- moves, shots --> zone
  neighbor -- entity states --> gateways
  gateways -- what this player can see --> clients
  clients -- input --> gateways
  mapping -. actions, at start-up .-> zone
  mapping -. looks, at start-up .-> clients
```

The game mapping sits beside the traffic. Zone servers and clients load it once, so no packet ever goes through it.

Each part of the core is behind an interface and can be replaced alone.

| Part | Job | First version |
| --- | --- | --- |
| Kernel | Tick loop and entities | Written for the project |
| Zone layout | Says which zone owns a point | A single zone, then a fixed grid |
| Navigation and collisions | Paths, rays, contacts | rerecast and Rapier |
| AI | Picks an action, then carries it out | Written for the project |
| Bus | Events, intentions, traffic between zones | In memory for tests, NATS for real |
| Player network | Gateways, states out, input in | UDP |
| Persistence | Keeps money, reputation, grudges | JetStream, then a database |

## Core and universes

The boundary fits in one sentence: anything with a real-world name belongs to a universe.

| The core provides | Modern urban | Medieval |
| --- | --- | --- |
| An entity with a position, a speed, a shape | Pedestrian, motorbike, plane | Villager, horse, cart |
| A ray or a projectile that hits or misses | Bullet, damage per weapon | Arrow, damage per blade |
| A path from one point to another | Sidewalk, street, highway | Trail, bridge, rampart |
| An intention to carry out | Chase a car | Hold the castle gate |
| An event to publish | Robbery, murder, sale | Pillage, duel, tax |

A universe contains three things:

- **Fast rules**, compiled into the zone server: ballistics, driving, carjacking.
- **Slow modules**, separate programs on the bus: economy, gangs, police, nemesis.
- **A game mapping**, which says how long actions take and how they look.

```
worldsim-server/
  core/               entities, ticks, AI, traits
  zones/              ZoneLayout trait, single zone, fixed grid
  navigation/  bus/  network/  persistence/
  zone-server/        program: core + fast rules of one universe
  gateway/            program
  coordinator/        program
  universes/urban/    fast rules, slow modules, mapping
  universes/medieval/ tiny, tests the boundary
  simulator/          bots, scenarios, measurements
```

## How the AI talks to a universe

The AI never sees the word “pistol”. A universe registers what its entities can do, as numbers and tags, and the AI picks the best option from those.

```rust
/// What a universe plugs into the zone server.
pub trait Universe {
    fn abilities(&self, entity: &Entity) -> &[Ability];
    fn interactions(&self) -> &[Interaction];
    fn apply(&self, action: &Action, world: &mut ZoneWorld) -> Outcome;
}

pub struct Ability {
    pub id: AbilityId,      // opaque to the AI
    pub range: Meters,      // pistol: 30, sword: 2
    pub cooldown: Ticks,
    pub tags: Tags,         // ranged, loud, lethal
}
```

The universe is compiled into the zone server, so these are plain function calls, with no message and no waiting.

**Interactions** cover concrete things such as carjacking. The core only supplies the mechanism: one entity does something to another, and the victim picks a reaction. The universe supplies the content.

| Interaction | Possible reactions | What tips the choice |
| --- | --- | --- |
| Carjacking | Fight, flee, take the car back | Courage, aggression |
| Horse theft | Call the guard, chase on foot | Courage, loyalty |

## Zones and coordinator

The rest of the code asks one question: who owns this position? The answer sits behind one interface, so everything else can be built before the split is chosen.

```rust
pub trait ZoneLayout {
    fn owner(&self, position: Vec3) -> ZoneId;
    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId>;
}
```

Work starts with a single zone that owns everything. A fixed grid follows, to exercise ghosts and handovers. A dedicated task then looks for the best split, without blocking anyone.

The drawing shows the leading candidate, Voronoi. Each zone has a center, and a point belongs to the nearest one. Centers gather where people are, so borders run between crowds instead of through them.

**Adjusting without moving everything.** Weighted Voronoi gives each center a weight. Changing a weight pushes a border without moving the center, so few entities change zone. The coordinator only acts when the load stays too high for a while.

**The algorithm is still open.** The load bench decides between these candidates.

| Candidate | Strength | Weakness |
| --- | --- | --- |
| Weighted Voronoi | Borders run between crowds | Moving a center can shift many entities at once |
| Fixed 100 m cells, handed to servers in groups | Cells never move, only their owner changes | Jagged borders |
| Quadtree | Simple to write and to debug | Can cut a crowd in two |
| Fixed grid | The baseline to beat | Does not adapt |

The winner has the fewest crossings, bounces and ghosts for the same tick time, over rush hour, concert and convoy.

**Switching maps at the same instant.** All zones share one tick counter.

1. Each zone publishes its load once per second.
2. The coordinator computes map version 7 and announces it for tick 50,000, a few seconds ahead.
3. Each zone confirms that it received it.
4. Once all have confirmed, the coordinator writes the verdict “committed” in the key-value store of [NATS](https://docs.nats.io/learn). The verdict is a key that can only be created once.
5. Shortly before tick 50,000, each zone that confirmed reads the verdict. If there is none, it writes “aborted” itself, which stops the coordinator from committing later.
6. Committed: every zone uses version 7. Aborted: every zone keeps version 6.

Waiting for a “committed” message is not enough. If it reaches one zone late, two zones run different maps. The model in `proofs/layout-switch` shows it in eight steps.

Entities then change server in small batches, not all at once. A zone that cannot reach the store pauses until it can, which is why it reads the verdict a little early.

**If the coordinator dies**, zones keep the current map and the game goes on. A restarted coordinator reads the last verdict from the store.

## Crossing a border

Near a border, the neighbor zone gets a read-only copy, the ghost. When the entity crosses the line, the ghost becomes the real one.

1. **Far from the border:** zone A simulates the entity, zone B does not know it.
2. **In the shared band:** A simulates it and sends its state to B 20 times per second. B holds a ghost that can be seen and shot at.
3. **It crosses the line:** A freezes it and sends the full handover, epoch 8, again and again until B acknowledges. B simulates it as soon as it arrives.
4. **On the other side:** B simulates it and sends its state to A, which now holds the ghost.

**A handover must never get lost.** Plain NATS can drop a message, so A keeps sending the handover until B acknowledges it. The epoch number prevents duplicates: the highest one wins.

**Shots** are resolved in the shooter’s zone, against the real target or its ghost. The result (“hit, 40 points”) goes to the zone that owns the target. Only that zone removes health and declares a death. Each shot has an identifier, so it never counts twice.

**The band** covers at least the longest sight or weapon range, 300 m to start with. A zone less than 600 m wide would be nothing but band, so that is the smallest useful size.

| Profile | Speed | Crosses 1 km in | Crosses the band in |
| --- | --- | --- | --- |
| Pedestrian | 5 km/h | 12 min | 3 min 36 s |
| Car on a highway | 130 km/h | 28 s | 8 s |
| Motorbike at full speed | 200 km/h | 18 s | 5 s |
| Plane | 900 km/h | 4 s | 1.2 s |

Planes are the worst case. A separate air layer with very large zones would spare them a server change every four seconds.

## Bus

One bus, three branches of subjects. The message type always comes second, so a module can listen to a whole type at once.

| Subject | Content | Guarantee |
| --- | --- | --- |
| `world.murder.gang-7` | A gameplay fact, with its position | JetStream: kept and replayable |
| `world.intent.gang-7` | What a module wants to happen, with a deadline | JetStream |
| `edge.state.12.13` | Ghosts, 20 times per second | Plain NATS: losing one is harmless |
| `edge.handover.12.13` | An entity changing zone | Must be acknowledged, sent again otherwise |
| `edge.hit.12.13` | A shot that landed across the border | Must be acknowledged, sent again otherwise |
| `control.load.12` | The load of a zone | Plain NATS |

- Slow modules only listen to `world`. They never see a zone number.
- `world.murder.*` returns every murder, `world.*.gang-7` the whole story of one gang.
- Messages use Protobuf, through the Rust library `prost`.
- A module that restarts picks up where it stopped, and tolerates receiving the same message twice.

## Gateways

A player connects to a gateway, never to a zone. When the player crosses a border, the gateway listens to another zone and the connection stays open.

- There are several gateways, and each one serves a share of the players. None of them is a single point of failure.
- A gateway holds no game state. If one dies, its players reconnect to another, and their state is still in the zones.
- Near a border, it listens to both zones, so the player sees both sides.
- It sends each player only what that player can see.
- Zones talk to gateways directly. Positions for players never go through the bus.

## Game mapping

The core says what an entity is and what it does. The mapping is a versioned data table, without code, in two parts.

| Part | Loaded by | Content |
| --- | --- | --- |
| Actions | Zone servers and clients | One entry per action ID: duration, end position, key moments. One sheet for everyone |
| Looks | Clients | A model for each entity. For each action, an animation or a call to the game’s own version. One table per kind of client |

The same state gives different pictures:

| State sent by the server | 3D client | Top-down view |
| --- | --- | --- |
| `pedestrian`, running, hurt | Local model, limping run | Orange dot |
| `motorbike`, riding, leaning left | Motorbike model, tilt | Blue arrow |
| `guard`, aiming at player 42 | Guard model, aiming pose | Red dot and a line |

A missing entry shows a default model and counts as an error. The table for an existing game would live outside this repository.

## Animations

The server decides when something starts, who wins and where everyone ends up. Clients decide how it looks in between.

| Family | Examples | Duration | What the server sends |
| --- | --- | --- | --- |
| Movement | Walk, run, drive, fall | None | Position, speed and stance, continuously. The client picks the animation that fits |
| Action | Open a door, reload, pull a driver out | Fixed, one per ID | Action ID, start tick, starting position |

**One ID, one duration.** A version that lasts longer or shorter gets another ID.

**Long interactions are split into phases.** The part that depends on the situation, such as running to the car, is movement and takes as long as it takes. Only the short gestures are actions.

```toml
[[interaction.carjack.phase]]
movement = "driver_door"
give_up_after = 5.0       # seconds

[[interaction.carjack.phase]]
action = "pull_driver_out"

[[interaction.carjack.phase]]
action = "get_in"

[action.pull_driver_out]
duration = 1.8            # seconds
ends_at = [1.2, 0.0]      # meters from the door
moments = { door_open = 0.6, driver_out = 1.4 }
```

### Reusing a game’s own animations

Transitions, footwork and door handling get complex fast, and a game already has them. A game client can therefore ask its game to play its own version of the whole interaction, instead of playing each ID.

| Moment | Server | Game client |
| --- | --- | --- |
| Start | Checks the distance and that the seat is free, then announces the interaction | Starts at once for its own player, and cancels if the server refuses |
| During | Runs the phases with their planned durations | Lets the game handle steps, doors and transitions |
| Decisions | Picks the victim’s reaction and the winner | None. The game’s own AI is off for these characters |
| End | Announces who sits where | Brings everyone to that result |

The game’s version rarely lasts exactly as long as the server’s. Starting values:

- **Finished early:** the client holds the last pose until the server’s end.
- **Up to 300 ms late:** the client lets it finish, then catches up.
- **Later than that:** the client cuts it and puts everyone in place.
- **Interrupted**, by a shot for example: the server sends the new state, and the client stops the animation wherever it is.
- **No equivalent in the game:** the client falls back to playing each ID.

## Simulation and performance

Two test benches, because one cannot do both jobs: replaying a bug exactly, and measuring a real load.

| Bench | How it runs | What it proves |
| --- | --- | --- |
| Replay | All zones in one program, simulated clock and network, injected failures. Same seed, same run | No entity lost or duplicated |
| Load | The real programs, the real NATS, 10,000 bots | Tick time, memory, network |

Across several machines, a fixed seed replays the bots’ decisions, not the exact order of messages. Hence the first bench, with [turmoil](https://docs.rs/crate/turmoil/latest) or [madsim](https://docs.rs/crate/madsim/latest).

**The map** comes from OpenStreetMap: Montpellier and its surroundings. It has a dense center, countryside, the A9 highway and an airport. OpenStreetMap must be credited, and a derived map is shared under the same license ([ODbL](https://www.openstreetmap.org/copyright)).

**The bots.** Starting shares, to adjust per scenario:

| Profile | Share | What it stresses |
| --- | --- | --- |
| Standing still | 30% | Crowds inside one zone |
| Pedestrian | 45% | Going back and forth over a border |
| City car | 18% | Navigation |
| Motorbike on the A9 | 5% | Many crossings in a row |
| Plane | 2% | The worst case |

**The scenarios:**

- Quiet city, then rush hour.
- Concert: 2,000 bots converge on one square.
- Convoy: 200 motorbikes together on the A9.
- Loss of a zone, then the coordinator, then a gateway, then NATS.

**The measurements**, exposed to Prometheus and shown in Grafana:

| Measurement | Starting limit |
| --- | --- |
| Entities lost or duplicated | 0, no tolerance |
| Tick time, 99% of ticks | Under 35 ms, out of 50 available |
| Zone crossings per bot per minute | Tracked per profile |
| Bounces: back in its old zone within 5 s | Under 1% of crossings |
| Ghosts per real entity | Under 0.5 |
| Reconnection after losing a gateway | Under 2 s |
| Bandwidth per player | Under 1 Mbit/s |

The network will probably be the first limit. With 100 visible entities, 40 bytes each and 20 updates per second, a player receives 0.64 Mbit/s. For 10,000 players that is 6.4 Gbit/s, or 640 Mbit/s per gateway with ten gateways.

**Improving continuously.** The load bench runs five times per scenario and keeps the median. A result more than 5% worse fails the test. To iterate, `/pstack:poteto-mode` has two playbooks made for this: `perf-issue` finds the cause of a slowdown, `hillclimb` improves one number step by step.

## Proofs

Tests check the cases someone thought of. Proofs check every case within a stated bound, which is what lost messages and racing threads call for.

| Question | Tool | When |
| --- | --- | --- |
| Can messages between servers arrive in an order that breaks the protocol? | TLA+ | Now, in `proofs/` |
| Can two threads of one program race? | Loom for small pieces, Shuttle for larger ones | As soon as there is shared state |
| Does this function hold for every input? | Kani | Geometry, epochs, decoding |
| Does it hold for any number of zones, with no bound? | Lean 4 | Only if a bounded check is not enough |

Two protocols are already checked:

| Protocol | What holds | Checked for |
| --- | --- | --- |
| Handover | An entity is never duplicated, never lost, never stuck, even when messages are lost, repeated or reordered | 3 zones, 3 handovers |
| Map switch | Two zones never use different maps, and nobody waits forever, even if the coordinator dies | 4 zones |

Each model also has broken variants, such as a handover without acknowledgment, and the checker catches every one of them. A pass covers the design, not the code: the replay bench covers the code.

## Project rules

They live in [rules.md](rules.md).

## To decide

- [ ] **Death of a zone server.** Its entities vanish with it today, and the model confirms it. Options: a snapshot every second, or a neighbor that keeps a full copy. A new epoch must keep the old server out if it was only cut off.
- [ ] **Planes.** A separate air layer, or the same zones as the ground? To settle with the load bench figures.
- [ ] **Crowds.** How many entities can a player see at most? That number sets the bandwidth and the cost of the concert.
- [ ] **Name of the universe.** “Modern urban” is provisional.
