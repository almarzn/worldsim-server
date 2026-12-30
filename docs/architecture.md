# worldsim-server architecture

## At a glance

worldsim-server is a multiplayer simulation server in Rust, for people who make MMO-type games. It runs an open world, aiming at 10,000 players, and the game shows it. A neutral core runs the world, and a swappable universe gives it its flavor. The first universe is modern urban.

- **The core** only knows entities, zones, paths, events and intentions.
- **The universe** brings weapons, vehicles, police and economy. A medieval one could take its place.
- **Zones** split the world between servers. A coordinator adjusts the zones, and the game keeps running if it dies.
- **Gateways** keep players connected while zones change around them.
- **Losing a server** costs a few seconds. Another one loads its entities from the store and carries on.
- **Tests come first:** 10,000 bots on a real map, with measurements that block any regression.

## Critical requirements

Everything below serves these five. When two designs compete, the one that serves them better wins.

| Requirement | What it means | How it is measured |
| --- | --- | --- |
| **Distributed** | The load spreads over as many servers as it needs. Adding a server adds capacity | Twice the zone servers carry at least 1.7 times the players, for the same tick time |
| **Modular** | Any game, new gameplay modules and new ways to interact plug in without changing the core | The medieval universe and a new slow module are added without touching the core |
| **Fast** | 10,000 players in one world | 99% of ticks under 35 ms, with 10,000 bots |
| **Highly available** | Losing a machine never stops the game | Each program is killed in turn, then a whole machine. Its zones are back within 10 s |
| **Recoverable** | A failure costs a few seconds at most, never a player's progress | The world goes back by less than 6 s. Money and items never go back |

The numbers are starting limits, to correct once the benches run.

**As close to stateless as possible.** Any server can be thrown away and replaced. Gateways and coordinators hold nothing that another one cannot find again. A zone server has to keep its entities in memory to run 20 ticks per second, so what it holds is a working copy, saved every 2.5 seconds.

## Overview

Whatever must react in milliseconds lives inside the zone server, in one program. Whatever can wait a second goes through the bus.

```mermaid
flowchart TB
  subgraph universe_slow[Universe: slow modules, react in seconds]
    economy[Economy] ~~~ gangs[Gang war] ~~~ police[Police] ~~~ nemesis[Nemesis]
  end
  bus[NATS bus]
  coordinator[Coordinator, plus one waiting]
  store[(Snapshot store)]
  database[(PostgreSQL)]
  subgraph zone[Zone server, one per zone, 20 ticks per second]
    core[Core: entities, AI, paths, collisions]
    fast[Universe: fast rules]
  end
  neighbor[Neighbor zone]
  gateways[Gateways]
  clients[Clients]
  mapping[(Game mapping)]
  bus -- events --> universe_slow
  universe_slow -- intentions, own events --> bus
  zone -- events --> bus
  bus -- intentions --> zone
  bus -- load --> coordinator
  coordinator -- zone map --> store
  neighbor <-- ghosts, handovers --> bus
  zone <-- snapshots, zone map --> store
  universe_slow <-- money, items, grudges --> database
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
| Kernel | Tick loop and entities | Two, written for the project: the simulation, or open ground where nobody lives, simple enough to check the first one against |
| Zone layout | Says which zone owns a point | A single zone, a fixed grid, and 100 m cells |
| Navigation and collisions | Paths, lanes, rays, contacts | Rapier for rays and for contacts with the ground and the walls. rerecast builds the navigation mesh, and the search over it is written for the project. It also reads the lanes and finds which turns cross |
| Traffic | Drives the rides along the lanes | Two, written for the project: one follows whoever is ahead, a simpler one drives by blocks, as trains do |
| Driving | Says which motions of a driver a zone takes | Two, written for the project: limits of speed, walls, ground and gravity, or limits of speed alone. |
| Crashes | Says when two rides crash, and what it does to them | Two, written for the project: upright boxes that push each other, or ghosts that go through each other, as in some races |
| AI | Picks what a character does next. The universe turns it into an order, and the zone server moves the body | Written for the project |
| Bus | Events, intentions, traffic between zones | In memory for tests, NATS for real |
| Player network | Gateways, states out, input in | UDP |
| Snapshot store | Brings entities back when a server dies | In memory for tests, the key-value store of NATS for real |
| Database | Keeps money, items, accounts, grudges | PostgreSQL, used by slow modules only |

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

- **Fast rules**, compiled into the zone server: ballistics, driving, carjacking, and what characters do, as state trees. A universe may drive its rides itself, or leave it to the zone server.
- **Slow modules**, separate programs on the bus: economy, gangs, police, nemesis. Each one has a small program of its own that connects it to the bus, so a module that crashes stops alone.
- **A game mapping**, which says how long actions take and how they look.

```
worldsim-server/
  world-messages/     events, intentions, outcomes, and the bus as a slow module sees it
  core/               entities, ticks, AI, traits
  zones/              ZoneLayout trait, single zone, fixed grid
  navigation/  bus/  network/  snapshots/
  mapping/            loads a universe's game mapping
  zone-server/        program: core + fast rules of one universe
  gateway/            program
  coordinator/        program
  universes/urban/    rules/, modules/ (economy, gangs, police, nemesis), programs/ (police), mapping
  universes/medieval/ rules/, tiny, tests the boundary
  simulator/          bots, scenarios, measurements, and a web page to play with its relay
  harness/            checks the crate graph against the rules
```

## How the AI talks to a universe

The AI never sees the word “pistol”. It reads numbers and tags, and answers in two steps:

1. **What to do.** The universe describes its characters as state trees. The AI walks the tree and picks a state, such as fleeing or fighting.
2. **With what, or on whom.** The universe registers what its entities can do, as abilities. The AI gives each option a score and picks the best one.

```rust
/// What a universe plugs into the zone server.
pub trait Universe {
    // Built.
    fn player(&self) -> KindId;
    fn player_stance(&self, wished: StanceId) -> StanceId;  // the last word on what a player asks for
    fn character(&self, seed: u64) -> Box<dyn Character>;
    fn resume(&self, seed: u64, saved: &Record) -> Box<dyn Character>;  // as `save` left it, on another server
    fn ride(&self, seed: u64) -> Option<Ride>;              // the size of a ride, how it moves and how it is driven, if anything rides
    fn signs(&self, state: &EntityState) -> Signs;          // from how far it is seen and heard
    fn look(&self, state: &EntityState) -> LookId;          // what tells it from others of its kind
    fn topics(&self) -> &[&'static str];                    // the events that characters cause
    fn errands(&self) -> &[&'static str];                   // the intentions that characters carry out
    fn ability(&self, own: &EntityState) -> Option<Ability>;  // what a player that looks like this can fire, aboard a ride or not
    // Later, with carjacking, and characters that choose between several abilities.
    fn interactions(&self) -> &[Interaction];
}

/// The mind of one character. The zone server keeps its body.
pub trait Character {
    fn kind(&self) -> KindId;
    fn notice(&mut self, now: Tick, own: &EntityState, other: &EntityState, sense: Sense);
    fn think(&mut self, now: Tick, own: &EntityState) -> Order;  // where to go or what to get away from, how fast
    fn ask(&mut self, now: Tick, errand: &Errand) -> bool;       // a module wants something. False if it never does that
    fn tell(&mut self) -> Option<Word>;                          // what slow modules should hear
    fn seeks(&self) -> Option<Description>;                      // the kind and the look that it is searching for
    fn save(&self, now: Tick) -> Record;                         // what it has lived through. Its seed says the rest
}

/// What drives the rides of one zone. The zone server gives them their IDs.
pub trait Traffic {
    fn states(&self) -> &[RideState];                       // all rides, in an order that only changes when some leave
    fn step(&mut self, in_the_way: &[Obstacle]);            // one tick. Someone on foot can step aside, a ride cannot
    fn ride(&self, number: usize) -> &Ride;                 // its size, for crashes
    fn hold(&mut self, number: usize, held: bool);          // after a crash it stands, and keeps its place on its lane

    // Without these, all rides stay in their zone.
    fn let_go(&mut self) -> Vec<LetGo>;                     // those that go on in another zone
    fn take_in(&mut self, universe: &dyn Universe, saved: &Record) -> bool;
    fn zones(&self) -> Vec<ZoneId>;                         // those that share lanes with this one
    fn show(&self) -> Vec<(usize, OnLane)>;                 // the rides on the lanes that come from there
    fn behind(&self, at: &OnLane) -> Option<ZoneId>;        // whose rides come up behind one there
    fn see(&mut self, open: &BTreeSet<ZoneId>, rides: Vec<OnLane>); // those on the lanes that go there

    // And without these, the map of the zones must not change.
    fn redraw(&mut self, owner: &dyn Fn(Vec3) -> ZoneId);   // drives nothing yet where it has just got to
    fn unsettled(&self) -> Vec<ZoneId>;                     // the zones that can have rides there
    fn settle(&mut self);                                   // all of them have come: it drives there too
}

pub struct Ability {
    pub range: f32,         // meters. Pistol: 60, sword: 2
    pub harm: u8,           // health that one shot takes away
    pub cooldown: u64,      // ticks before the next shot
    pub stance: StanceId,   // what the others see while it lasts
    // Later, for the AI: an ID that means nothing to it, and tags such as ranged, loud or lethal.
}

/// What one character knows right now, as numbers. A tag is worth 0 or 1.
pub trait Facts {
    fn number(&self, fact: FactId) -> f32;
}

/// How a state touches the world.
pub trait Tasks {
    fn forget_all(&mut self);                       // the character starts from the top
    fn enter(&mut self, task: TaskId);
    fn resume(&mut self, task: TaskId);             // already active, on another server
    fn tick(&mut self, task: TaskId) -> Status;     // running, done or failed
    fn exit(&mut self, task: TaskId);
}
```

The universe is compiled into the zone server, so these are plain function calls, with no message and no waiting.

**The universe says what, the zone server says how.** A character orders “away from there, at 4 m/s”. The zone server finds the way, walks the body around the walls and decides what the character can notice. So a universe knows no wall and no path, and the zone server does not know why anyone runs.

**Three numbers say what an entity looks like:** its kind, its stance and its health. The core and the network carry them without knowing what they mean, with one exception: at 0 health, the zone server lays the entity down, whatever the universe. Its state also says which ride it is in, if any: a client then draws the ride alone. That of a ride says how it leans. A stance lasts, such as holding a weapon, so a player asks for it with each wish, and losing one does no harm.

**Characters notice little, on purpose.** Each one looks around and thinks 5 times per second within 100 m of a player, and twice per second far from all of them, by turns. One who searches for someone takes the short turn wherever it is. In between, it carries out its last order. So where the rules of a state tree say one tick, count one turn: 4 ticks near a player or for one who searches, 10 for the others. The universe says which entities are worth it, such as an armed player or someone who screams, and an ordinary crowd costs almost nothing. Sight needs a clear line, within 100 degrees to each side, or all around for whoever is on its guard: someone who flees looks back. Hearing goes through walls. Whoever is hit always knows who did it, seen or not, and thinks at once. One look casts 4 rays at most, and of those that it only hears, it reports the 8 clearest in each stance: in a battle everybody is loud, and screams nearby do not drown a shot. Also, a zone searches 32 paths per tick at most: the others wait their turn, and walk straight on meanwhile. These are starting values.

**A character says what it saw, never whom.** To slow modules, a sight is a kind, a stance, a look, a place, a heading and a time. A look is what tells an entity from others of its kind, such as clothes, and two people can have the same one. So whoever goes by a description can take one person for another. A character who searches for someone also notices whoever fits the description, even without a weapon, within 40 m and with a clear line. In a crowd, those who fit take 2 of its 4 rays at most when others are worth one, so a weapon still shows.

**Each zone makes its characters.** It does so when it starts, near the start of the map, as many as the map of the zones says, and only on its own ground. With a `--layout`, each zone that starts with ground has `--characters` of them: else it would make them for its neighbors without end. Players then make some of them leave, or draw them elsewhere, see below. One that is killed lies there for 20 s, then another one with a new ID takes its place somewhere else, once there is room. They do not fire yet. One that walks past the line changes zone, see [Crossing a border](#crossing-a-border). So does a ride of the traffic, see [The traffic of several zones](#the-traffic-of-several-zones). The store gives each server that starts a number of its own, which says nothing about its zone, and the IDs of two servers are 2^32 apart. So no two characters or rides have the same ID, even after a crash, until the numbers come round after 262,144 starts. Without a `--layout`, the number is always 0. They count in what a player can receive, like everyone else.

**Characters make way for players.** A place has room for 150 players and characters, counted in its square of 50 m and the eight around it, and the players come first, but for the few who search for someone. Rides do not count yet. When there are too many, characters leave:

| Players around | What the surplus does |
| --- | --- |
| None | Nothing, as long as a player is within 300 m: nobody sees them |
| Some | It walks away, and disappears once no player within 100 m can see it. After 20 s, it also does so in sight, from 50 m on, and after 40 s from 20 m on |
| 150 or more, so that they fill the room | It disappears from 50 m on, even in sight. Closer, it walks away, and disappears from 20 m on after 5 s, and anywhere after 20 s |

Each of these times is up to 10 s longer for some, so that a crowd does not go in one instant. When the players reach 150, the time that one has already made way counts too. Meanwhile the zone server overrides where the universe sends the character, and it walks at 1.4 m/s or faster. Whoever is busy with someone, such as a person who flees, stays, unless the players fill the room or are all out of reach, see below. Whoever searches for someone, such as an officer on an errand, stays even then: a new one would only have to come again. So a place can hold a little more than its room. New characters come out of sight, and only once there is room for 15 more, so that a street does not flicker when a player walks to and fro. One that has waited to come for 20 s may also appear in sight, from 50 m on, and after 40 s from 20 m on: with players everywhere, no place is out of sight, and the town would stay empty. `--room` sets the number. These are starting values.

**Characters follow the players.** `--characters` is how many a zone makes by itself, too few to fill a large map. Those that arrive from a neighbor come on top: see [Crossing a border](#crossing-a-border). So with players in the zone, a character more than 300 m from all of them disappears, which is as far as a player is shown anyone, and comes back within 150 m of one. Every square of 50 m with players in it has the same chance, so a crowd does not take them all from someone who is alone. Whoever searches for someone stays where it is. With no player, nobody moves, and those on top go. A zone knows its own players, and those of its neighbors within 150 m of the line: someone who looks across from farther can see a character of the other side disappear.

**Rides go by themselves**, also from one zone to the next, see [The traffic of several zones](#the-traffic-of-several-zones). The zone server places up to as many as `--traffic` says on the lanes, and a `Traffic` drives them. A universe brings its own by implementing that trait, and whoever builds the zone server hands it over. The zone server has two:

- **`Following`**, which the program uses. Each ride follows whoever is ahead, takes a turn only once its whole way to a lane with room is granted, and brakes for whoever is on foot in front of it. It passes slowly someone who has stood there for 8 s, and does no harm.
- **`Blocks`**, the simple one, which stays in one zone. A lane or a turn holds one ride at a time, and a ride goes on only once everything up to a stretch that holds all of it is free. It moves at a constant speed, and stops short of people on foot until they leave.

The same tests hold both to it: nothing overlaps, every ride gets somewhere at low density, people are stopped for, and a run repeats. The IDs of the rides come after those of the characters.

**Players drive rides of their own.** As many as `--rides` says stand beside the lanes nearest the start, out of the way of the traffic. A player who is near gets in, one per ride. How the driving is checked is under [Driving](#driving). The driver does not walk, and can be hit. It gets out beside the ride, once that is slow enough and on the ground. The universe says for each ride from how near and up to which speed one gets in and out, how fast it must go to harm or kill someone, and whether one can fire from it. In both universes so far, nobody does. Such a shot starts at the eyes, but no higher than the roof of the ride, and does not turn the driver. A shot aimed before one gets in or out is not fired after. Two minutes after its driver left, a ride goes back to its place. In another zone it disappears instead, and a new one stands at its place. The traffic never passes through these rides: it waits, however long. When they touch, both are pushed, see [Crashes](#crashes).

**A state tree is data.** States sit inside each other, such as “flee” and “fight” inside “threatened”. Each one has conditions, a score, tasks and transitions, and all of them refer to facts, tasks and events by the names that the universe declared. The tree is checked once, at start-up: an unknown name is an error there, never in the middle of a game. So is a tree where a character would stop choosing, see below.

**Scores depend on the situation and on the person.** Health and distance are facts, and so is courage. With the same tree and the same threat, one character fights and another flees. The active state can get a small bonus, so that nobody hesitates between two close scores.

**A sequence goes to its end.** An event, a condition, or the end of a state leads somewhere: reload, then aim, then shoot. The character is busy with that whole sequence. The AI notes why it started, on which state it is written, where it has led and where it is now. Until it is over, scores leave alone every state between the one where it is written and the one where it is. Three things still cut it:

- **A state on the way closes**: its conditions stop holding, its score falls to 0, or it is a group with nothing open inside. Nothing leads into a closed state either.
- **A better state further up**, beside the state where the sequence is written, or above it.
- **Something new**: an event, or a condition that has just started to hold. A condition never cuts what one before it started. The conditions nearest to the root come first, then those written first.

**Once a sequence is over, the AI chooses again**, in every group that the sequence went through, and without the small bonus. If another sequence keeps the character there, as when a thief has two reasons to hide, the AI chooses again once that one is over too. The same goes for a sequence that a closed state cuts. A sequence is over when:

- **A state finishes and leads nowhere.** A group without a task never finishes. After an event, the sequence is over there when what is inside is over.
- **It comes back to a state where it has been.** A patrol makes one round, then the AI chooses again. A condition is different: its sequence turns as long as the condition holds.
- **Its condition has stopped.** A thief who hides from a guard comes out once the guard is gone. If the sequence was at its next state, such as fleeing, that one stops too.

**The end of a group waits for what crosses it.** The task of a group can finish while an event from further up keeps a state inside it busy, such as a stagger. The character finishes the stagger first.

**One step makes one change**, in this order:

1. **An event.** The deepest active state that handles it decides. If it names a state that is already active, nothing starts over, but the character is busy there from now on. If two events of the same tick lead to different places, the one that the deepest state handles wins, and the other is lost.
2. **A condition that leads somewhere**, such as “flee when there is a threat”. It only counts while the state that it is written on is active, so it only leads inside that state. One that has just started leads at once, or one tick later if an event leads elsewhere. One that held already waits until the character is free, and those after it that lead to the same place wait behind it.
3. **A result or a better score.** From the root down, the AI takes the first state that finished, or that a better one beats by more than its bonus. It replaces that state, and the states around it go on. A finished state follows its transition, or that of the nearest group around it that has one, even if the task of that group still runs. Without any, the next condition that holds leads, and then the AI chooses again in its place.

A soldier under threat who is hit staggers, then goes back to the fight. The threat was there before the hit, so it does not cut the stagger. A new threat does.

**A condition leads once.** With “when there is a threat, call the police” and “after the call, flee”, the character calls once, then flees. The condition has had its turn when the whole sequence is done. It counts again after it has stopped holding. If the threat is still there after the flight, scores decide. What happens on the way matters:

- **Something cuts the sequence.** A citizen who is hit while fleeing has not finished. After the stagger, the sequence starts again from the call.
- **A state of the sequence fails**, and no transition says what to do. The condition leads again after the time given below. A guard who misses attacks again.
- **The sequence leaves the state that the condition is written on**, or starts it over. The condition has had its turn, and the rest goes on as after an event.

To stay somewhere for as long as a condition holds, name a state whose task does not finish, or a group without a task. In such a group the character goes on choosing between the states inside, but the states beside the group wait, however good they are.

**A condition stops after one second.** It must not hold for that long before it counts as stopped. A fact that goes back and forth around its limit changes nothing. In exchange, the character reacts to the end of a threat one second late.

A condition on a group starts to count one tick after the character enters the group. To avoid that tick in the wrong state, put the condition of the state on the state itself as well.

**A state that fails is left aside for a while**, so that the next best one gets its chance. An attack that cannot reach anyone does not start again at every tick. It lasts one second, unless the author says otherwise. Scores, conditions and groups that take their first open state skip that state, and a group that would only try it again. This does not apply when a transition says what to do after the failure, or when nothing else is open.

A transition whose target is closed counts for nothing: the next one written is tried, then those of the group around.

**Two traps are refused at start-up**, with the names of the states:

- **A condition that leads outside the state it is written on.** The character would leave that state, the condition would stop counting, and two of them would send the character back and forth at every tick. Write the condition on the group around both states.
- **A condition that leads to a ring beside another state**, such as “when there is an enemy, chase, then shoot, then chase again” beside “flee”. The sequence never ends, so the character would never flee while the enemy is there, even with the best score. Let the condition lead to a group that holds the ring and “flee”, or make one of the states end without a transition. A tree where only something new should stop the ring can ask for an exception, `allow_rings`.

The second check follows the transitions, not the values of the facts, so it can refuse a ring that the facts never allow. It only looks beside the ring, inside the state that the condition is written on. It misses one rare case: an event leads to a state around the ring, and the states beside that one then wait as well.

A group chooses the best score, or the first state that is open. The second kind only chooses when it is entered, when the active state inside it finishes or closes, or when a sequence that went through it is over. When nothing at all is open, the character waits.

**A task lasts as long as it needs.** Fleeing takes many ticks, so the universe starts a task, continues it each time the character thinks, and stops it when the AI leaves the state. Each time, the task gives an order, and the zone server moves the body. When the character changes server, the new one **resumes** the task and never starts it again. A move never starts a task twice. A crash can fire a shot twice, and so can a new version of the AI, see [When a zone server dies](#when-a-zone-server-dies).

**Memory is short.** A character keeps what it last knew about someone, with a certainty that halves at a regular pace. The universe chooses what is remembered, how fast each person forgets, and how many others fit. Of two things known about the same person, the surer one stays, so a rumor does not erase what the character has just seen. The order in which they arrive changes nothing. The core refuses a memory that could last more than 10 minutes. Anything longer, such as a grudge, belongs to a slow module.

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

Work started with a single zone that owns everything. `--layout WEST,SOUTH,SIDE,COLUMNS,ROWS` splits the world in 100 m cells: at first, each zone has a square of `SIDE` meters, a multiple of 100. `--zones` says how many zones there are, if some start without any ground, for servers to come. Once the world runs, the coordinator gives cells from one zone to another.

**Servers share the zones out themselves.** Each one asks the store for the lease of a zone, one zone after the other, until it gets one. A server that finds every zone taken is a spare: it has loaded the world, and keeps asking. So nothing has to notice a dead server, and no single program can stop the others from taking over. The number of zones never changes, only their ground does: a player saved in a zone always finds a server that has it. The store remembers the `--layout` and the `--zones` that it began with, and a server with others refuses to start. When a server starts, characters and rides appear near the start of the world in the zone that owns it, and around the nearest lane in the others.

**The choice: 100 m cells, handed to servers in groups.** A cell never moves, only its owner changes. Borders follow the empty places, one cell at a time.

**Adjusting without moving everything.** Each zone publishes its load once per second: how many players and characters are in each cell. The coordinator counts 1 for a player and 0.33 for a character, as measured. It acts only when the busiest zone has more than 1.25 times its share, and as much to do as with 300 players, for 5 s. It then gives cells away, one by one, as long as that lowers the total cost. Overload costs, and so does a border through a crowd. A cell goes to a zone beside it, or to the one with the least to do, even far from its ground: a server that has just come gets some that way. In one map, a zone gives away at most 500 players, or a single cell if it has more, so a large change takes several maps, at least 25 s apart. A zone without a server neither gives nor gets ground.

**The 75 m margin.** An entity changes server only once it is 75 m past the line. Without a margin, 9% of the crossings are bounces. Only a player who wants a ride of the other zone goes there sooner, and stays while it is near that ride, see [Crossing a border](#crossing-a-border).

A throwaway prototype compared five layouts, with 10,000 simulated players on the map of Montpellier. The players walk or drive alone or in small groups, chase each other and fight. Mean of 10 runs, with a 50 m margin and groups that stay together:

| Candidate | Ghosts per 100 players | Crossings per player per hour | Busiest server, 1 is ideal | Weakness |
| --- | --- | --- | --- | --- |
| **100 m cells** | 24.9 | 7.9 | 1.43 | Jagged borders, and a new map more often |
| Weighted Voronoi | 31.2 | 8.9 | 1.50 | Moving a center can shift many entities at once |
| Quadtree | 37.7 | 9.9 | 1.62 | Can cut a crowd in two |
| k-d tree | 26.7 | 8.2 | 2.11 | One server gets twice its share |
| Fixed grid | 14.5 | 5.3 | 6.35 | Does not adapt |

Cells beat Voronoi in the 10 runs. With a 75 m margin, 0.8% of their crossings are bounces. The figures and their limits are in [prototypes/zoning](../prototypes/zoning/README.md).

**The load bench still has to confirm it.** The prototype counts players, not milliseconds. If the bench disagrees, weighted Voronoi is the second choice, behind the same interface.

**Switching maps at the same instant.** All zones share one tick counter. It never goes back, even when every server restarts, as long as the clocks of the NATS machines agree.

With several zones, the clock of the store is that counter. Each renewal of a lease says what time it is there, and the server works out how far its own clock is from it, give or take half of the time that the answer took. It starts from that time, then follows it by 5 ms per renewal at most, which is 1% of the pace. A server without `--layout` numbers its first tick from the clock of its machine. So one that replaces it must run on a machine whose clock is not behind by more than the time it takes to come back. If it is, players see a frozen world for that much longer.

1. The coordinator writes the next map in the key-value store of [NATS](https://docs.nats.io/learn). The store takes it only if nobody else wrote one meanwhile, and if the last one counts already. It gives it a date, on its own clock.
2. The map counts 10 s after that date.
3. Each zone reads the last map every time it renews its lease, twice per second. The record holds the map before as well, so one read is enough to know which one counts, and until when.
4. At the first tick that is 10 s past the date, every zone uses the new map.

**Nobody votes, and nobody waits.** A server that has not renewed its lease for 3 s stops anyway. So one that still runs has read the store less than 3 s ago, and knows of every map that counts. The first design asked each zone to confirm, then wrote a verdict: one slow server would have held back all the others. The model in `proofs/layout-switch` checks the new one, and shows what goes wrong without each of its precautions: if a server went on without reading, if it counted its 3 s from the answer, if the coordinator dated the map, if a second map could come before the first counts, or if a map counted too soon.

**Then those on the ground that changed hands leave it.** For 10 s after a new map, whoever is on ground that its zone has given away goes to the new owner at once, without the 75 m margin: a cell alone would never empty otherwise. At most 16 players, 16 characters and 16 rides per zone leave in one tick, and each one crosses as in [Crossing a border](#crossing-a-border). A player who sleeps goes when it wakes, however late. So do those that a new server loads, since it does not know which ground its zone had.

- **Characters keep their number.** The map says how many each zone has, and those of a cell are given along with it. For those 10 s, no character appears and none leaves because there are too many: else some would appear on one side while as many disappear on the other.
- **A parked ride goes with the ground of its place**, and takes the place along, even if its server dies meanwhile. Only in the first two ticks or so, before the store has heard of a ride that nobody ever drove, does the ride go with its server. If the ride of a place is away when the ground changes hands, a new one takes the place, and the one that is away disappears once it is left, as any ride far from its zone.
- **A car of the traffic goes with its junction**, see [When the map changes](#when-the-map-changes).

**If the coordinator dies**, zones keep their map and the game goes on. It holds nothing that another one cannot find again: the map is in the store, and the loads come again each second. A second coordinator is always waiting. It leads once the lease of the first one is over, after 5 s. Even two at once would do no harm, since the store takes one map at a time.

**In trials** with the real programs on one machine, 200 players on foot stood in the ground of one zone out of four. After one map, the zones had 59, 41, 52 and 47 of them. The bench judged what 40 of the players saw: no freeze, no jump over 0.04 m, nobody missing, and an input counted after 88 ms at most in 99% of the cases, as with zones that do not change. In a city, a crowd that walked for 5 minutes got four maps. With a server killed around each of three moments and the coordinator killed too, all 200 players were still there at the end, once each. The players of a dead server wait for the next one for about 5 s, as before.

## Crossing a border

Near a border, the neighbor zone gets a read-only copy, the ghost. When the entity crosses the line, the ghost becomes the real one.

1. **Far from the border:** zone A simulates the entity, zone B does not know it.
2. **In the shared band:** A simulates it and sends its state to B 20 times per second. B holds a ghost that can be seen and shot at.
3. **It crosses the line:** A freezes it and sends the full handover, epoch 8, again and again until B acknowledges. B saves it in the snapshot store, then simulates it. A frozen character sees and hears nothing, so it never knows what happened around it at that moment. A hit is not lost, see below.
4. **On the other side:** B simulates it and sends its state to A, which now holds the ghost.

**Written so far: players and characters, each one alone in its group, and the ride that a player drives.** The zone that owns the start of the world is the door: only it lets a new player in, and it asks the store first, because the player may be asleep in another zone. While that zone has no server, a new player waits for the spare. A player sees both sides, because the gateway listens to both zones, and shots cross the line, see below.

**A character takes its whole mind along:** what it remembers, how it is hurt, and where it is in its AI. It keeps its ID. The zone that it leaves makes another one in its place, and the zone that it reaches has one more than `--characters` says. One of those on top is not replaced when it dies or makes way, and goes at once when there is no player to see it. In two trials with the real programs and NATS on one machine, four zones and 60 bots, characters changed zone 55 times in 4 minutes. Nobody showed them for one tick as a rule. With five servers killed, the longest was 2.1 s, for one that went to a zone while a spare took it over. No character was in two zones.

**A handover must never get lost.** Plain NATS can drop a message, so A keeps sending the handover until B acknowledges it. The epoch number prevents duplicates: the store accepts a handover only if its epoch is higher than the one it holds.

**Shots** are resolved in the shooter’s zone, against the real target or its ghost. The result (“hit, 40 points”) goes to the zone that owns the target. Only that zone removes health and declares a death. The shooter’s zone sends the result again until the owner acknowledges it. Each shot has a number, and the target keeps the list of the numbers it took. So a repeated message never counts twice. These rules make it hold when the target changes zone, or when a server crashes:

- A zone does not answer a hit on a frozen target. The next owner takes it when it is sent again.
- The target keeps one list for each zone that shoots at it, because two zones can use the same number. The lists go with the target in the handover, and are saved in the same record as the health.
- Each hit also says which is the oldest one on this target that the shooter’s zone still sends. The target forgets the numbers of that zone before that one, and refuses them from then on: a late copy does not count.
- The numbers of a zone always grow. A zone that restarts takes numbers that it has never used.
- A hit goes to the last owner that the shooter’s zone heard of: the zone that showed the ghost. A zone that does not have the target says nothing. While nobody answers, the shooter’s zone asks the store who has the target, 250 ms after the shot and then every second, outside the tick, and sends the hit there. It can be itself. If the store has no record, or the marker of a removed entity, it stops sending. Otherwise it would send for ever. This design had the wrong zone ask the store and answer with the new owner, until the code was written: one message less does the same.
- A character has no record until it first changes zone. So when the store has none, the shooter’s zone goes on. It can also be the zone that the character has just left: the screen of a player still shows it, and no other zone does yet. That zone keeps the hit until the store says who took the character. The last zone that had the character answers a hit on one that is no more, and the marker in the store says which zone that is. A zone says nothing for 10 s about one that left it: by then, a hit is too old to take health. A new server does not know who left the one before it, so it can answer for them. Such a hit is lost, like others in a crash.
- A hit older than 5 s is answered, but takes no health: the target may have gone out and got up since. The model has no clock: for it, such a hit was dealt with.

**Ghosts, as written so far.** At each tick, a zone tells each neighbor about its entities within 150 m of the line or beyond it: someone who crosses stays with its zone for 75 m more, and must see from there as far as a shot goes. A player there can hit them, characters notice them, and the traffic brakes for those on foot. They are not simulated, but for a ride that this zone just pushed: see [Crashes](#crashes). A zone keeps the pictures of each ghost for 250 ms, apart from those of all others, so a message that is lost or late hides nobody else. One that is not shown for 250 ms is gone. With 2,500 players on each side within 140 m of the line, showing them, taking those of the other side and keeping the players took 1.7 ms per tick in all (half of the ticks, two zones in one program without NATS).

What ghosts do not do yet:

- **A ride of the traffic that a crash pushed off its lane** is seen by the traffic of the other zone only where it stood on its lane. A ride of a player crashes with those of the other zone, traffic included, up to 150 m from the line: see [Crashes](#crashes).
- **A player who sends nothing for 10 s leaves the world.** A hit that arrives after that takes no health, as for any target that is gone.

**A ride crosses with its driver**, in the same handover. It keeps its ID, the `placed` of its last decision and the bank of its driver, so the driver feels nothing. The handover says which seed the universe made the ride from, since every zone has the same universe.

- **A ride has a record and an epoch of its own**, from the moment someone first drives it. The next zone asks the store for the ride, then for the driver, and only then says that the handover arrived. A driver crosses once its ride has a record and no save of it is on its way.
- **No record says who drives.** The driver's can be older than the moment when it got out, and someone else may have driven the ride away since: it would be there twice. So after a crash the ride stands there with nobody aboard, and its driver is on foot. Both are saved in the same tick, so they are at the same place, and a driver whose client still asks for the ride is soon back at the wheel. They are two writes: when the server dies between them, the two can be up to 2.5 s of driving apart.
- **A crash can part them, never double them or lose the ride.** The next zone can have the ride while a new server of the zone before has loaded the driver. The ride then stands alone near the line.
- **A new server gives new IDs to the rides that it stands itself.** Those that it loads keep theirs. Those of the server before it can still be in another zone.
- **To get in a ride of the other zone, a player goes to that zone first.** Its own zone hands it over once it is within 8 m of the ride. From there on, that zone decides, as for any ride. As long as the player wants to get in and is that near, it stays with the zone of the ride, even 75 m past the line.
- **A ride that is left in another zone disappears after 2 min.** At home, a ride goes back to its place then. When a ride leaves for another zone, a new one stands at its place after the same time, unless it came back before. The ride keeps its place in mind from zone to zone. One that comes back later takes it again, unless someone has driven the new one. The store keeps an empty record of a ride that disappeared: without it, a late handover would bring it back. Nothing deletes that record yet.
- **A ride that nobody ever drove is not saved**, unless a new map gave its place to another zone. A new server stands others at the same places. One that it loads takes its own place again, instead of the one that stands there. Any other that nobody drove and that is in the way goes, until its place is free.
- **Who was run over is hit once.** The handover says whom the ride still touches. And someone of the other zone whose pictures are lost still counts as touched for 1 s.
- **A lost answer of the store puts the driver on foot**, beside its ride. The zone cannot tell whether it or the server before it took the handover, so it loads the record.

The model is `proofs/ride`.

**In one zone, today**, a shot is applied at once, so there is no such message yet:

- **The client says where it aimed and which tick was on screen.** The zone does the rest: the ray starts at the eyes of the shooter as the zone has them, and stops at the range, at a wall or at the first body.
- **Targets are looked up where the shooter saw them**, up to 250 ms before the last tick. Otherwise everyone would have to aim ahead of whoever runs. Going farther back would hit people well after they took cover, so with a slower connection you aim ahead for the rest. Ghosts have the same record of the last ticks.
- **The universe says who can fire and what it does**, from the stance: an armed player fires every 250 ms and takes 34 points out of 100. While it fires, its stance says so to everyone. The core knows no weapon.
- **A shot is answered in any case, and fired only if it can be.** One that comes too early waits for the weapon, up to 4 of them. A fifth one, one that is over 1 s old, or one from a player who is not armed or is down, does nothing.
- **All the shots of a tick count together.** Two players can kill each other in the same tick, and the order of the packets does not decide who wins.
- **At 0 health, an entity lies there** and does nothing. A player gets up after 5 s in full health, at least 50 m away, or as far as the zone finds a place in a few tries. What it aimed at before that is not fired. Health does not come back by itself. A player keeps its health when it leaves and comes back, if the server has a `--layout`. Without one, nothing is saved, and it has full health.

These are starting values.

**The band** covers at least the longest sight or weapon range, 300 m to start with. So far, ghosts are shown within 150 m of the line, as far as a shot goes. A zone less than 600 m wide would be nothing but band, so that is the smallest useful size.

| Profile | Speed | Crosses 1 km in | Crosses the band in |
| --- | --- | --- | --- |
| Pedestrian | 5 km/h | 12 min | 3 min 36 s |
| Car on a highway | 130 km/h | 28 s | 8 s |
| Motorbike at full speed | 200 km/h | 18 s | 5 s |
| Plane | 900 km/h | 4 s | 1.2 s |

Planes are the worst case. They use the same zones as everyone else for now, because few players fly.

## Groups stay together

**Entities that interact are always simulated by the same server:** the two sides of a fight, a chase, friends in a car. They form a group, and no border ever cuts a group. An entity alone is a group of one.

- **The core knows groups, not gangs.** The universe says who joins and who leaves.
- **A group crosses as one entity would**, in one handover with one epoch, once every member is 75 m past the line.
- **Until then, some members are outside their zone.** Their server also receives a ghost of everything around them, as far as they see and shoot.
- **To join, both groups must be on the same server.** The smaller one is handed over first. Until it arrives, shots cross the border as described above. So the first shot at a stranger can cross, and the next ones do not.
- **A member who goes too far leaves the group.** Otherwise a group could stretch across the map.
- **A passer-by is not in the group.** Another server may simulate them, but their ghost can be seen and hit. They join only if they shoot or get hit.
- **Two fights side by side are two groups**, as long as nobody shoots from one into the other.

**One write moves the whole group.** The snapshot store keeps two kinds of records:

| Record | What it holds |
| --- | --- |
| Group | Its zone, its epoch, and the state of each member when it arrived |
| Entity | Its group, its state, and a version that goes up by one with each write |

The record of an entity in a group never names a zone. For now each player is a group of one, so its one record holds both, with the zone. If each member named one, a server that dies in the middle of a handover would leave half of the group on each side.

Joining or leaving a group is one write in the record of the entity. The server simulates both groups before, during and after, so nobody changes hands.

| Precaution | Without it |
| --- | --- |
| The zone is written once, in the record of the group | A crash during a handover splits the group between two servers |
| A server only joins groups that it simulates itself | Two servers simulate the entity that joins |
| A group leaves only once every write about its members is answered | An entity leaves with its old group, while the store puts it in a group that stayed |
| The store refuses a write based on an old version of the record | A repeated message brings an old group back, and creates a second copy |
| Loading an entity gives its record a new version | A write sent by the dead server arrives late and creates a second copy |
| A new server loads every member before it hands the group over | The store still accepts a late write from a server that no longer owns the entity |
| A server goes on loading entities that the store puts in its groups | A late write moves an entity to a group already loaded, and nobody simulates it again |
| A group that comes back replaces the old, frozen copy | An entity that left the group in the meantime is simulated twice |

The model in `proofs/group` breaks as soon as one is removed.

**How big a group can get.** A group cannot be cut, so one server must carry all of it. The limit is the smallest of four numbers:

| What limits it | How to compute it | Today |
| --- | --- | --- |
| Balance between servers | A third of the average number of players per server | 208 with 16 servers, 104 with 32 |
| What a player can receive | 1 Mbit/s, divided by about 30 bytes 20 times per second | About 200 entities in sight at every tick, strangers included. About 800 when they [take turns](#gateways) |
| One handover is one message | 1 MB, the default limit of [NATS](https://docs.nats.io/running-a-nats-service/configuration), divided by the size of a saved entity | Unknown, the size is not set yet |
| Tick time | The largest fight that a server carries on top of its usual load, with 99% of ticks under 35 ms | Unknown, the load bench measures it |

**The limit starts at 100 members.** In the prototype, the largest group in a fight had 22. The third comes from the prototype too: up to there, one giant fight does not make the busiest server any busier.

**When a group is full, nobody else joins.** A newcomer keeps their own group. If another server simulates them, their shots go through ghosts, as for any border. So the promise “never cut” holds up to the limit, and the fight goes on beyond it.

## When a zone server dies

Each zone server saves what matters to the players every 2.5 seconds. When it dies, another server loads it and carries on, a few seconds behind.

1. The dead server stops renewing its lease, a key that expires after 5 s.
2. A spare server takes the zone. This is written in a key that only changes if nobody else changed it first, so a zone never gets two new servers.
3. The new server loads every group that the store gives to its zone, each with a new epoch, then every member, each with a new version. It fills the streets with new passers-by, whose minds come from the universe.
4. Gateways listen to the new server. Players stay connected, and see their part of the world frozen until then.

**Written so far:** the first step, then a spare takes the lease itself and loads the players of the zone. It loads the rides that someone has driven too. New passers-by and other rides appear, and those that the store still has are marked as removed. A player who drove is on foot in the place of its ride, and gets in again. A server that has lost its zone ends, and the service manager of the machine must start it again: it is then the spare. The store keeps one copy of each record so far, on one NATS server: three copies come with three machines.

**In a trial** with the real programs and one NATS server on one machine, 60 bots stood in a zone whose server was killed with `kill -9`. They were back after 5.0 s, at most 9 m from where they had been. A server that was only frozen for 8 s lost its zone to the spare, and stopped before its next tick when it went on.

With NATS killed for 8 s, the two zones stopped after 3 s. The screens of 60 bots stood still for 6.8 s, and the bots were back at most 19 m from where they had been. With NATS and every zone server killed at once, it took 5.2 s and at most 9 m. These are single runs too.

In four more trials, one player drove back and forth across the line between two zones, and the server that had it was killed 47 times in all. It was back at the wheel of the same ride within 5.5 s each time.

**A server that is only cut off costs more.** It goes on for up to 3 s after its last renewal, and what happens then is not saved. This is why a save comes every 2.5 s and not every 5 s: 5.5 s in all is still less than 6 s. Nobody is in two places meanwhile: it has stopped before the store gives its zone away.

**Who gets saved:**

| Entity | When |
| --- | --- |
| Players | Every 2.5 s, if something changed |
| Rides that a player has driven | The same, together with whoever drives them |
| Characters tied to a player: in a fight with one, or carrying out an intention | Every 2.5 s, if something changed, and when an intention ends |
| Passers-by | Only when they arrive in another zone, or join a group |

A group is never handed over before each member has its record. Only a character alone is: the zone that takes it writes its first record before it simulates it. Saving everyone at a border keeps a single crossing protocol, and nobody is ever simulated twice. A passer-by that the store still has after a crash does not come back: a new one takes its place elsewhere, otherwise they would all come back in a line along the border. Saves are spread over the 2.5 seconds, so they never all leave on the same tick.

**One record per group and one per entity, never one per zone.** For a character, the state in its record includes where it is in its AI, and its short memory, so that it does not forget a player by crossing a border. All of it comes from the same tick. “Everything in zone 3” is a question to the store, not a file. A file per zone would be wrong as soon as one entity crosses a border.

The AI is saved by the names of its active states and of their tasks, with the tick of its last change, the results it has not acted on yet, the sequences that the character is busy with, the conditions that have not stopped and whether they have had their turn, and the states left aside after a failure. A condition is named by its state and the state it leads to, so a new version can add others around it. Every other kind of AI goes through the same interface: a bot that plays a fixed list of tasks is saved by its position in the list and the name of the task there.

**Written so far:** both universes save and resume their characters, as a `Record` of plain fields with numbers. The core has a trait for it, `Keep`, and the macros `kept!` and `kept_as_inside!` write it for a type. Two versions of a server run side by side during an update, so a later one can add a field, never change what one means. The code of the tick stops there: turning a record into bytes is for the zone server (rules 9 and 20). In the tests, one that goes to another server at random moments does the same as its twin that stays, at every tick. A character is saved when it arrives in a zone, and not again. After a crash, the new server takes out of the world those that the store gives it back, since it has made as many new ones.

**When the AI has changed** between two versions of a server, an active state may be gone, or have other tasks. The new server does not guess. It tells the universe to drop every task that the character still has, then starts that character again from the top of its AI. The character keeps its short memory. What a task did when it started can then happen a second time, since it is a new start.

In the rest of this section, an entity moves with its group, and the epoch is the one of the group. These precautions keep an entity from being lost or simulated twice. The model in `proofs/handover` breaks as soon as one is removed.

| Precaution | Without it |
| --- | --- |
| A zone saves an entity it receives **before** it simulates it | The old zone dies, its replacement loads the entity again, and two servers simulate it |
| The store refuses a save from a former owner | A late save gives the entity back to a zone that no longer has it |
| Loading an entity gives it a new epoch | A handover sent by the dead server arrives late and creates a second copy |
| A server that cannot reach the store stops by itself after 3 s, before its lease ends | The old server was only cut off, and it simulates the same entities as the new one |
| A server also loads an entity when it holds an older, frozen copy | The answer to a save gets lost, and the entity stays frozen for good |
| An entity that is removed leaves a marker in the store for an hour | A late handover brings it back |

The model in `proofs/ai-save` does the same for what the record holds:

| Precaution | Without it |
| --- | --- |
| A new server resumes the active task | What the task did when it started happens twice |
| The AI, and what its tasks did to the character, are saved at the same tick | The AI goes back further than the character, and does again what is already done |
| A server compares the tasks of the active states with its own | It resumes a task that never started, and never ends the old one |
| The universe drops the old tasks before the AI starts from the top | What an old task was doing never ends |
| The record holds the results that the AI has not acted on yet | The character stays on a task that is finished |
| The record says what the character is busy with, and why | Scores cut the sequence after a change of server |
| The record holds the conditions that have not stopped, and the states left aside | The character does again what it has just done, or what has just failed. See `proofs/reaction` |
| The record holds the short memory | The character forgets a player by crossing a border |
| The store refuses a save based on an old version of the record, as for groups | A save sent again arrives late, and the next crash goes back further |

**After a crash, a shot can count twice, or not at all.** The shooter and the target each have their own record, saved at different ticks. If the target was saved after the hit and the shooter before it, the shooter can fire again: that is a new shot, with a new number. If the target was saved before the hit, the hit is gone. So is a hit that the shooter’s zone was still sending when it died. This is accepted: it only concerns the last few seconds before a crash, and saving everyone at the same tick would send all the saves at once. Money and items are kept by the database, and never go back.

In the first table, the fourth precaution needs clocks that run at the same speed, not clocks that show the same time.

```rust
// A sketch. The final signatures are settled before the code.
pub trait SnapshotStore {
    /// One write gives a whole group to a zone. Refused unless the epoch is higher than the stored one.
    fn take(&self, group: GroupId, zone: ZoneId, epoch: Epoch, members: &[(EntityId, Snapshot)]) -> Result<(), Refused>;
    /// Refused if the record changed since `version`. Also how an entity joins or leaves a group.
    fn save(&self, entity: EntityId, group: GroupId, version: Version, snapshot: &Snapshot) -> Result<Version, Refused>;
    fn groups_of(&self, zone: ZoneId) -> Vec<(GroupId, Epoch)>;
    fn members_of(&self, group: GroupId) -> Vec<(EntityId, Version, Snapshot)>;
    /// Who simulates an entity, through its group. `None` without a record. The marker of a removed entity gives its last zone.
    fn owner_of(&self, entity: EntityId) -> Option<ZoneId>;
}
```

- **First version:** the key-value store of NATS, which is already there. Any replacement must refuse a save as described above, and never forget one it accepted. That takes three copies on three machines.
- **One store or several:** both work, but several are split by record ID, never by zone. Two zones must compare the same record during a handover. No step writes two records at once.
- **In code**, `Store` in the crate `snapshots` takes questions and gives answers later, so that the tick never waits. It holds one record per player, per ride that someone has driven and per character that has changed zone, with its zone, its epoch and its state. A driver and its ride cross in one handover, but each has its own epoch, see [Crossing a border](#crossing-a-border). Groups come with the first entities that must stay together. The leases are in the same store.
- **The tick never waits.** Saves leave in the background. An entity that has just arrived waits for its own. One that crosses first waits for a save that is on its way, its own or that of its ride, a few milliseconds.
- **The cost:** 10,000 players and 5,000 characters tied to them make 6,000 writes per second at most, plus the crossings, the joins, the leaves and the intentions that end. Each player at the wheel adds the writes of its ride, so 4,000 more if all of them drive. Saving 50,000 entities every second would have made 50,000. The load bench must confirm that the store keeps up.

If the whole of NATS goes down, every zone stops, then loads its entities again when it is back. If it comes back without its disks, the programs create the stream of the bus again, but what it held is lost.

If one NATS machine loses power, a program gives up on it after 1.5 s, and is connected to another within 2.5 s. If that machine led a stream, NATS elects another leader first. Storing a message then took up to 7.5 s in a trial with three servers on one machine. No test repeats it yet.

## What is kept where

| Data | Where | After a crash |
| --- | --- | --- |
| Position, health, current action, active AI states, short memory | Memory of the zone server, and the snapshot store | A few seconds back |
| Events and intentions | JetStream, for a limited time, see [To decide](#to-decide) | Nothing lost |
| Money, items, accounts, grudges | PostgreSQL, through the slow module in charge | Nothing lost |
| Zone map, leases, connection number of each player, how many servers have started, the layout that the store began with | Key-value store of NATS | Nothing lost |

- Each slow module owns its data. No other program reads its tables.
- A module whose memory only matters for a few minutes needs no database: it reads the stream again. See [Police](#police).
- A sale is one transaction: the money and the item change hands together.
- NATS runs as three servers, PostgreSQL with a second one ready to take over.

## Bus

One bus, three branches of subjects. The message type always comes second, so a module can listen to a whole type at once.

| Subject | Content | Guarantee |
| --- | --- | --- |
| `world.murder.gang-7` | A gameplay fact, with its position | JetStream: kept and replayable |
| `world.intent.gang-7` | What a module wants to happen, with a deadline | JetStream |
| `world.outcome.gang-7` | How an intention ended | JetStream |
| `edge.state.12.13` | Ghosts, 20 times per second | Plain NATS: losing one is harmless |
| `edge.handover.12.13` | A group changing zone, with all its members. For a player, also the connection and the last input. For a ride, also the ticks of its last pushes, the pushes that wait for an answer, and the ticks of the last answers. Or one character alone, with its seed, its saved mind, its body, the hits that it took and what modules asked of it. Or one ride of the traffic, with the number of the server that it left | Must be acknowledged, sent again otherwise |
| `edge.hit.12.13` | A shot that landed across the border | Must be acknowledged, sent again otherwise |
| `edge.push.12.13` | What a crash does to a ride of the other zone, see [Crashes](#crashes) | Must be acknowledged, sent again otherwise |
| `edge.lanes.12.13` | The rides of zone 12 on the lanes that lead there from another zone, those that it handed over and that nobody has shown yet, and the newest such message that it had from zone 13 and from the others, 20 times per second | Plain NATS: losing one is harmless |
| `control.load.12` | The load of a zone | Plain NATS |

- Slow modules only listen to `world`. They never see a zone number.
- `world.murder.*` returns every murder, `world.*.gang-7` the whole story of one gang.
- Messages use Protobuf, through the Rust library `prost`.
- A module that restarts picks up where it stopped, and tolerates receiving the same message twice.
- A module holds 100 messages without an answer at most, and has 5 s to answer each. A zone server holds 1,000.
- The bus recognizes a copy for 2 minutes. A later copy reaches the readers again.

### Intentions

An intention is always short. It says what a module wants now, such as “ambush player 42”, and expires on its own.

- **The type sets the lifetime.** A module declares its types of intentions when it starts, each with a lifetime. The core refuses a type without one.
- **Long memory stays in the module.** A nemesis keeps its grudge for weeks in the database, and sends a short intention when the moment comes. The core never hears about the grudge. What a character itself remembers lasts 10 minutes at most.
- **Every intention gets an outcome.** It has an ID, and the zone publishes how it ended: done, failed or expired. The nemesis then calms down or tries again.
- **Silence means expired.** No outcome comes if the zone died, if the character was already down or gone when the intention came, or if it has already been asked 1,000 things that are not forgotten yet. None comes either if the character crosses into a zone that does not know the module or the kind of errand, while it carries the intention out. A character that goes down with an intention ends it as expired, 15 s before the deadline. Another one that waited behind it then ends as failed. The zones stop carrying it out 15 s before the deadline, by the clock of the zone where the character started the errand, which leaves time for the outcome to arrive. At the deadline, a zone drops the intention and ends nothing more. It remembers how it ended for 15 s more, until the deadline has passed on every clock. An end that it saved before the deadline can still go out during that time: it is true, only late. At the deadline, the module reads everything the bus still holds for it, then counts the intention as expired. If two outcomes come, the first one counts. So a lifetime is always more than 15 s, and 10 minutes at most. Both are starting values.

- **An intention arrives at least once, and carrying it out twice changes nothing.** It names one character and a goal, such as “be on guard at the gate”, never a step, such as “walk 10 m further”. The zone compares the world with the goal and only does what is missing. So a module that hears nothing can safely ask again. The replay bench checks it: each intention carried out twice in a row must leave the same world as once.
- **Times are in milliseconds, not in ticks.** A slow module runs outside the zone servers and has no ticks. The clocks of all programs, NATS servers included, must agree to within 5 s, well under the 15 s. An intention that says it left more than 5 s after the bus stored it is refused.

An intention reaches every zone server. The one that has the character carries it out.

| Precaution | Without it |
| --- | --- |
| A module records an intention before it sends it | A restart forgets it |
| A module acts on an outcome and records it in one transaction, then acknowledges it | A restart acts twice, or loses the outcome |
| A module waits a while after the zones have stopped, then reads what the bus holds | A zone carries out what the module gave up on, or an outcome is ignored |
| A zone keeps every intention until its deadline, and a new server reads the recent ones again | Nobody carries it out |
| A character stops 15 s before the deadline, by the clock of the zone where it started the errand | The character does what the module gave up on |
| The saved state of the character says how the intention ended, until 15 s after the deadline | It is carried out twice, or a zone whose clock is behind says that something done has expired |
| All of that goes with the character when it changes zone | The next zone starts it again |
| A zone says that an intention expired only once the character has stopped, by the clock that it started with | The clock of the next zone is ahead, and it says that something still going on has expired |
| A zone ends nothing once the deadline has passed | It forgot that the character did it, and says that it expired |
| A zone saves the character, then publishes the outcome until the bus has it. The next server does the same | A crash undoes what the module was told, or the module hears nothing |

The model in `proofs/intention` breaks as soon as one is removed.

The check of the clock is not in the model. The tests of the bus cover it: without it, an intention from a clock that runs ahead stays alive for longer than its lifetime.

**One case is accepted: expired, but done.** A server crashes after it saved how an intention ended, and before it published it. If the next server is back after the deadline, the module has already counted the intention as expired. If it asks again, the goal is already reached, and nothing happens twice.

If a module dies, the world goes on. Nobody decides on revenge until it is back.

**In the zone server**, one part sits between the simulation and the bus. Before each tick, it takes what the bus has and sends characters on errands. After it, it publishes what they said and how errands ended. It never waits. `--modules` lists the modules that may ask something of a character, the most important first. An intention for a character that is elsewhere is kept until its deadline, because the character may be on its way. What a character was asked crosses the line with it: the errand that it is on, those that wait, and how each one ended, until 15 s after the deadline. The next zone says again how they ended, because the zone before may have died too early to say it. The tick at which the character stops goes with it too, so a zone whose clock is ahead waits for that tick before it says that the intention expired. If a zone does not know a module or a kind of errand, an intention that waits fails, and one that has started ends in silence. The time on the way counts for nothing: an officer who searches has as much left to do as before. A zone remembers at most 1,000 intentions for one character, a starting value, so that all of them fit in one handover. It drops any more in silence. As characters are not saved between two crossings, a new server has new people, and what the old ones were asked ends in silence. It still reads the intentions of the last 10 minutes, because one of them can be for a character on its way to it.

### Police

The first slow module that runs. Four parts, each of which knows only its own:

1. **Witnesses.** A passer-by who sees a drawn weapon flees. Four in ten then call the police, once they have seen no weapon and heard no scream for 2 s. A call takes 3 s, and a weapon that comes back into sight, or a shot, cuts it. One who only heard the shot, or was hit from behind, flees whoever fired, but cannot describe them, so does not call.
2. **Officers.** They are characters too, as many percent of the crowd as `--patrol` says. They say where they are every 10 s. One who sees a weapon, or the suspect it was sent for, goes after them, and says where every 3 s. So does one who is hit, seen or not: an officer turns to whoever fired and can describe them. A driver who runs into an officer is treated the same, and a case opens. One who runs into a passer-by is not: whoever is hit flees, and nobody calls.
3. **The module.** It groups the sightings of one look into a case. It sends officers to search a circle around the newest one, and the circle grows with time.
4. **The bus** between them. The module reads no position but those that events carry (rule 10).

| A case is | When | Officers | Closes without news after |
| --- | --- | --- | --- |
| Reported | A witness called | 2 | 45 s |
| Confirmed | An officer saw the suspect | 4 | 60 s |
| A manhunt | Officers still see the suspect after 60 s, or find them again twice | 8 | 120 s |

An officer who stays within 3 m of a suspect without a weapon for 5 s has caught them, and the case is over. What other officers still say about that suspect changes nothing, but a weapon that comes out again, or an officer hurt by them, is a new case, at once. An officer who dies of it tells nobody, so a caught suspect who runs one down without a weapon in hand opens no case yet. Nothing happens to the player yet. All of these are starting values.

**The stream is its memory.** A new instance reads the last 10 minutes again, which is the longest lifetime of an intention: the sightings, its own intentions and their outcomes. It sends nothing before it has caught up. Before a deadline counts as silence, it reads what the bus holds. The model in `proofs/stream-memory` breaks as soon as one of these is removed.

**What made a case bad can be older than that.** So the module notes the level of an open case in the stream, as an event of its own such as `world.case_hunted.*`: when it goes up, then every 5 minutes. A new instance reads the note, and the case is as bad as before. It holds for an outage of up to 5 minutes, see `proofs/case-level`. A suspect counts as slippery when officers lose and find them again twice within 5 minutes, counted from the sighting before the first loss, which the stream still holds too.

This replaces the first two precautions of the table above for a module that owns nothing that lasts. A module with money, items or grudges needs its database.

**Limits, for now.**

- One instance runs at a time. When it dies, someone has to start it again, and officers on an errand finish it alone meanwhile.
- A module cannot call an errand off. Officers go on until they find nothing, or until it expires.
- Someone in a car is seen, described and caught as if on foot. No officer drives yet, so a car leaves them behind. A case expects someone on foot: a driver faster than about 18 m/s is a new suspect at each sighting, so one chase can open several cases, each with its own officers.
- Officers do not fire, and do not go where they hear a shot. One that is killed is replaced on its errand 30 s after it last spoke.
- After a restart, an officer without an errand is unknown until it speaks, for 10 s at most.
- When the police is down for more than 5 minutes, a long case can come back less bad than it was.

### Modules by different authors

- **A module never calls another one, and never reads its data.** It publishes its own events, such as `world.turf_changed.gang-7`, and any other module can listen. The gang module does not know that an economy module raises prices when turf changes hands.
- **Its events are its public interface.** A new version can add a field, never remove or change one. Anything else is a new type of event.
- **The server ranks the modules.** Two modules can want the same character at the same time. If each one set its own priority, they would all claim the highest. So whoever runs the server sets the order, and a module only sorts its own intentions.

```toml
# Set by whoever runs the server, highest rank first.
modules = ["police", "gangs", "economy"]
```

The zone applies this order. The higher rank gets the character. The other intention waits until its deadline, or ends as failed if it had already started.

### Several NATS clusters

Everything starts on one cluster of three servers. If it saturates, each group of neighboring zones gets its own cluster, and NATS links them into a [super-cluster](https://docs.nats.io/learn/topologies/super-clusters).

- A message only goes to another cluster if someone there listens to it. Two zones on either side of a group border hear each other, and no zone has to relay anything.
- Each kept stream lives in one cluster. Saves are split between clusters by entity ID. How to split the kept events is settled when the need comes.
- The load bench says when to split. The code of the zones does not change.

## Gateways

A player connects to a gateway, never to a zone. When the player crosses a border, the gateway listens to another zone and the connection stays open.

- There are several gateways, and each one serves a share of the players. None of them is a single point of failure.
- A gateway holds no game state. If one dies, its players reconnect to another, and their state is still in the zones.
- Near a border, it listens to both zones, so the player sees both sides.
- It sends each player only what that player can see.
- Zones talk to gateways directly, over UDP as between gateways and players. Positions for players never go through the bus: a late one is worth nothing, because the next one replaces it 50 ms later, or up to 200 ms later in a crowd that takes turns.
- A zone server sends its states to anyone who asks for them, and takes input from anyone. So its port stays on a private network that only the gateways reach.
- A gateway puts the inputs that came in the same few milliseconds in one datagram for each zone server. One datagram for each input took half of the processor time of a zone server, only to receive them.

**In a crowd, those around a player take turns.** About 200 entities fit in one tick of 1 Mbit/s. When there are more, the gateway sends first those who have waited the longest, and the player's own entity in every tick. It keeps up to 4 ticks' worth of the nearest ones, about 800, so each comes back within 4 ticks. An entity whose datagram was late keeps its place in the queue for 10 ticks. A client draws 100 ms in the past, except the other rides for whoever [drives](#crashes), and goes on for up to 300 ms at the last velocity, so nobody stops on screen in between, even when one state is lost. Those farther away are not sent. When each entity was last sent is only a note: a gateway that has lost it starts again with the nearest.

**To find the zone of a player**, a gateway is given the addresses of every zone server, spares included, and listens to all of them. It sends the input of a player to the server that sent the newest state of its entity. When a zone goes silent while others go on, its players get nothing newer for 15 s, so their world stands still instead of emptying. When the gateway has no state of an entity, for a new player or after a crash, it sends the input to all: the zone that has the entity takes it, and the others ignore it. So a gateway needs no store, and does not know how the world is split. With tens of zones, each gateway would get far more than it needs. Then it reads in the store the record of the entity, then the server of that zone, and listens near its players only.

**To notice a dead gateway**, a client needs to tell it from a dead zone. So a gateway sends each client something at least every 200 ms, even when it has no state to show. A client that hears nothing at all for 1 s connects through another gateway. When only the zone is gone, the client stays where it is and waits. Once gateways read the store, one that cannot reach it for 3 s will close its connections, so that its players go elsewhere. These delays are starting values.

**Input is of two kinds.** A wish, such as “walk north”, is replaced by the next one, so losing it does no harm. A shot happens once, so the client sends it again until a state answers it. Each packet holds the newest wish and every shot without an answer. Two more things work like a wish, because the newest one replaces the others: which ride the player wants to be in, and where its driver has taken it, see [Driving](#driving). When another device takes the entity, the client drops the shots that wait: the player who takes control back does not fire what was meant for before.

**Each connection has a number**, one more than the last. It comes from a key of the player in the key-value store, which only changes if nobody else changed it first. Packets are numbered within a connection.

Until a gateway reads the store, the number is the time on the clock of the gateway, in milliseconds. When the zone says that a higher number has the entity, the gateway tells the player only if the zone had named this connection before. Otherwise the other one was there first and a clock is wrong, so this one takes a number above, once the player has seen the other in control. It can also be that two devices came in the same tick: then either one may keep the entity. The model is `proofs/connection`.

A zone server saves the number of a connection as soon as it changes, so the next one knows it after a crash. Without a `--layout`, nothing is saved: a device that was replaced can move the entity until the next packet of the later one, if its gateway did not hear that it was replaced.

**One device at a time.** A connection takes over its entity with its first input. The gateway tells the earlier one that it was replaced, and it stays out until the player takes control back on that device. Otherwise two devices would throw each other out forever.

**A player who says nothing** loses its place little by little. The entity stops after 500 ms. The gateway forgets the session after 5 s, and the client says hello again by itself. The entity leaves the zone after 10 s. It comes back for an input sent after the player saw it gone, whatever the number of the connection, as after a crash. With a `--layout`, its zone keeps it asleep and it comes back where it was. Without one, it comes back near the start of the map.

**Too many at once.** A zone lets in at most 200 entities per tick, and the others come in the next ones. A gateway refuses players above a limit, 5,000 unless told otherwise. These are starting values.

**An address has to prove itself.** A new client must send back a number that the gateway sent to its address. A packet from a new address moves nothing: the client connects again from there. So a copied packet cannot turn the states of a player against someone else.

**A client needs a tick before its input counts.** So a zone sends its tick even when it holds nobody, and a gateway passes it on to every player that it has no entity for. Otherwise nobody could ever enter an empty zone, or come back to one that has restarted.

| Precaution | Without it |
| --- | --- |
| The zone ignores a packet that is not newer than the last one | A repeated packet counts twice |
| The zone ignores an earlier connection | An old connection still moves the entity |
| A handover carries the connection, the last packet, the last shot and the tick of the last load | The next zone applies an old packet again |
| A new server reads the number of the connection in the store | An old connection takes control back after a crash |
| Each packet and each shot carries the tick that was on screen. After a crash, the zone ignores an older packet, and answers an older shot without firing it | The new server applies them a second time |
| A gateway notes which connection has the entity as soon as the zone says so, not at the next input | The earlier of two devices takes the entity back |
| A zone forgets the number of an entity that left | A player who comes back through a gateway whose clock is late is ignored for a minute |
| A shot keeps its number when the player changes connection | It is fired twice |
| A frozen entity takes no input | A shot is answered but never fired |
| A zone sends gateways only the entities that it simulates, never a ghost or a frozen copy | The screen goes back in time |
| The receiver of a handover starts after the tick of the freeze | The screen goes back in time |
| The client only shows a state with a later tick | The screen goes back in time |

After a crash, the new server must start at a later tick than the last one of the dead server. The model in `proofs/gateway` breaks as soon as one precaution is removed.

### Driving

A ride at 30 m/s goes 3 m while a packet makes the round trip in 100 ms. So driving is optimistic: the client of the driver moves the ride at once, and the zone checks each motion afterwards. It takes the motion, or keeps the ride where it was and says so. This is for rides that a player drives, and nothing else: the zone still decides who is aboard, who is hit, and everything about a walker.

**What the zone checks** is behind a trait, `Judge`. `Limits` checks speed, gain of speed, walls, ground and gravity, at the end of a motion and on the straight way to it. `Speeds` leaves out the walls and the ground, for what flies.

**Late packets are not cheating.** Each driver has a bank of time that gains one tick per tick, up to 10. A motion costs the time that the ride needs for it at 110% of its top speed. Several motions that arrive together after a gap are paid from the bank, and nobody goes faster than the limit for long. A ride whose driver says nothing for 500 ms stands, and may then go on as fast as before. These are starting values.

**Others see a late ride go on.** Motions leave at an even pace, but some ticks get none and the next one two. Shown as they come, a ride at 25 m/s would stop and jump by 1.25 m. So for up to 4 ticks without a motion, the zone shows it going on at its velocity, along the ground or falling through the air, and up to the next wall. The state does not say that this place is a guess. Shots and characters go by it as well, since it is what a shooter sees. Motions count from the last place that the zone accepted, and so do crashes, except for a ride of another zone: see [Crashes](#crashes). A motion does not say when it left, so a ride still shifts by one tick when its packets become slower or faster.

**A ride may fly.** The state and the motion of a ride carry its real height, how far its front points up (pitch) and how far its left side does (roll). So everyone sees it jump, roll over and land. A few centimeters above the ground are its springs. From 50 cm on it is in the air, and the zone holds it to gravity: no higher than the slope of the last 2 m throws it at the speed that it really goes, plus 2 m/s for its springs, or 6 m/s for 1.5 s after a crash. Then it must come down. Its motions may come up to 500 ms late, as for the bank. A cheat can hang in the air for that long, but not stay there, and cannot take off from flat ground. A refusal or a crash in the air gives it no new height, or it would climb from one to the next.

**The zone makes it fall when nobody drives it there.** This is so after a refusal, after a crash in the air, when its driver is silent for 500 ms or is out. It falls straight or as the crash pushed it, and lands on its wheels. If it lands on the edge of something, the zone moves it to the nearest place where it can stand, up to 4 m away: from inside a wall it could never leave. A refusal on the ground puts it back on its wheels too. Nobody gets out in the air.

**Nobody checks how a ride leans.** Its driver says it, and only what is on screen goes by it. Walls and crashes count a box that stands upright and turns with the heading. A ride that nobody drove says nothing of it, and a client lays it on the ground that it knows. Other engines send a quaternion. Three angles take less room here: a ride on flat ground sends nothing more than before, as does everyone on foot.

**A ledge holds a ride until all of it is over.** While a corner of the ride still stands on the top, the zone keeps it up there. Below, a part of it would be inside the ledge, and the physics engine of the client would push it out again and again. What it falls faster does not count as a gain of its engine, as long as gravity can do it.

**`placed` says which decision a motion starts from.** It is the tick at which the zone last decided by itself where the ride is: when the driver got in, or at a correction. A ride that falls because its driver is silent keeps its number, and the next motion is judged from where it fell. Every motion repeats it, and the zone ignores a motion with another one. Otherwise the motions that were on their way would undo the correction.

| Precaution | Without it |
| --- | --- |
| The zone ignores a motion that starts from another decision | A late motion undoes the correction |
| `placed` is a tick, not a count | After a crash, the new server gives an old number again, and takes a motion from before |
| The client starts again only from a state of the ride as new as `placed` | It starts from the place that the zone has just refused |
| The client only takes a later state | It ends up elsewhere than the zone |

**Which ride a player wants to be in is a wish**, like a walk. A device that has not said it changes nothing, so a player who changes device stays at the wheel. A client that sees the zone put its player out stops asking.

The model is `proofs/driving`. How a ride changes zone is in [Crossing a border](#crossing-a-border).

### The traffic of several zones

The models are `proofs/lane`, and `proofs/lane-switch` for a map that changes. `zone-server/src/shared_lanes.rs` is their code.

**Each junction is whole in one zone.** Rides take turns at a junction without blocking each other because one server sees all who ask. So the line between two zones does not cut the traffic. A lane that leads from one junction to another is cut in its middle, or 30 m after its start if that is farther. Lanes shorter than 45 m have no cut, and tie the junctions at their ends together. A junction, or several that are tied, goes with its halves of the lanes around to the zone that owns the middle of its ends. Every zone works out the same, from the same lanes and the same map.

**A ride crosses once its front passes the cut.** Its zone takes it out of the world and hands it over as it does a character, with its seed, its place, its speed and its random numbers, so it goes on as it would have. The next zone drives it once the store has written it down. After a crash, a new server makes new rides, so a record only keeps a second copy from coming in.

**Why no two rides touch.** After the cut, nobody else gets on the lane, and those that are there only drive on. So a late picture shows them too far back, which is safe. The rest follows from the model:

- The zone before keeps a ride that left in the way of those behind it, until the other zone shows a picture made after it took that ride. The answer alone is not enough: the picture in use can be older.
- It takes a ride that left as standing still once 6 ticks have passed, twice what a move takes. Those behind brake for it then.
- Without pictures, it goes by the last one, for as long as it takes. It ignores one that is older than the last.
- A new server places no ride within 15 m before a cut, where the rear of one that has just crossed can be, nor where one that comes at full speed could not stop.
- A new server lets no ride go within 15 m of a cut until the other zone says that it has heard it. From then on, that zone takes no ride from the servers before it.
- A new server takes a ride only from a server that has heard it. Otherwise that server may be dead, and a new one may have rides at the same place.

When a zone has no server, the rides that lead there wait, and those behind them queue.

#### When the map changes

**No cut ever moves, only junctions change hands.** Each lane has its cut at the same place under every map, even while one zone has both halves. So the rules above still hold after a change, and only the junctions that changed hands need more:

1. Before the first tick of the new map, a zone hands over every ride whose front is on a part that it lost, all at once. A ride takes along its way, the turns that it was granted, how long it has waited, and its slide if it has just crashed. Turns beyond a cut that now leads to another zone are taken back.
2. The zone that gets a junction moves nothing there until it has a picture made under the new map from each zone that had or has something there or next to it, and every ride that those pictures say is on its way there. A zone says that of each ride that it sent on, unless the ride has just crossed a cut of the map that counts, and it says so to whoever has the place of the ride now, not to the zone where it went. A zone also waits for its own rides that have to come back.
3. A ride that reaches a zone after that zone has lost the junction is handed on in the same tick. If it comes in front of others on its lane, those behind it give back the turns that they have not taken yet: else they would wait for it, and it for their turns.

With more than two zones, two more precautions are needed, and the model shows what goes wrong without each:

- A zone shows the rides that it handed over to everyone behind them, not only to the zone where they go. Else a third zone would see an empty place meanwhile.
- A zone stops showing such a ride because of a picture of the next zone. Its own next picture counts only for those who have that picture too. Until then, they go by the one before.

On a good network, a ride is out of the world for 3 ticks when its junction changes hands, the same as when it crosses a cut.

**In trials** with the real programs on one machine, four zones shared 240 rides on 2.4 km of Montpellier, and a crowd of 200 players that moved made three maps count in two minutes. The rides changed server 312 times. None was lost or there twice, none was unseen for more than 4 ticks, and none touched another after the first map. On the screens of 40 of the players, over a mobile network, nobody who moved stood still for more than 0.18 s, and nobody jumped more than 0.16 m. With three servers killed around a map change, two pairs of rides were at one place for a while, as the limits below say.

#### Limits of the traffic of several zones

- A ride longer than 13 m has no room at a cut, so with several zones the traffic has none.
- A ride brakes before a cut that leads to another zone as if it had to stop at the end of that lane, because only the next zone can grant it the junction there.
- A zone drives some rides on the ground of another. It sees the people there only within 150 m of its own ground, and those farther away are run through without harm. On the lanes of Montpellier with zones of 1 km, 8% of the length is on the ground of another zone, and 217 lanes out of 95,115 go farther than 150 m from the ground of their zone.
- Each zone makes `--traffic` rides when it starts, and nothing evens out their number later.
- On a real map, two rides sometimes brush past each other where lanes cross at an angle, with one zone as with several. With 240 rides in the middle of Montpellier, that is from 0 to 3 times per minute.
- If a server dies within seconds of a new map, two rides can be at one place for a while, because the new server knows nothing of those that were on their way. They drive apart, and nobody gets stuck.

### Crashes

A `Crashes` looks at two rides that are near and answers where they are after it, or that nothing happens. The rest of this section is about the one with boxes.

Two clients each see the other ride a little late. If each worked out the crash for itself, they would disagree on it. So the zone decides, once and for both rides, and everyone sees its result.

1. After everyone has moved, the zone looks for boxes that overlap by more than 10 cm, also on the way of a long motion. Two that close in at 1.5 m/s or less only touch: they are left to their drivers up to 30 cm, and what the slower one covers in a tick toward the other, but never over half of a ride. Else two drivers bumper to bumper would be corrected at every tick. For a crash, it shares out the speed at which the two meet by their weights, which are the ground that they cover, and pushes them apart. A ride does not turn in a crash yet.
2. A driver gets a new `placed`, as after a correction, so what it sent before the crash moves nothing.
3. A ride that was hit slides, slower and slower, up to the next wall, or until its driver moves it again.
4. A ride of the traffic keeps its place on its lane, so that nobody else takes it. It slides, stands for 3 s, goes back the way it came at 2 m/s and drives on. It waits for its way to be free, but for 20 s at most: two of them could wait for each other for ever.
5. A driver says how fast it goes. The zone only believes it if that fits where its last motions led, and otherwise takes the speed that they give. The first motion after a silence counts for all of that time, not for one tick. So nobody makes up a crash, or hides one.

**The client of a driver shows the crash at once.** It works out the same thing for its own ride, sends the motion that led there, and waits for the answer of the zone for 400 ms at most. While its player drives, it draws the other rides where they should be by now instead of 100 ms ago. Otherwise the player would run into what it does not see yet.

**A client with a physics engine must lean in.** Such an engine never lets two bodies overlap, and the zone looks for boxes that do. So at a crash, the client says that its ride went a little further into the other one, 50 cm and what it covers in 25 ms, and then waits for the answer. Without this, the zone decided only half of the crashes that a client felt on a perfect connection. With it, it decides nine out of ten.

**A driver who runs into someone on foot** harms them once, as much as the speed says. That is the speed the driver claims, but no more than what the ride really did. The universe gives the speeds for each ride: from 3 m/s on, and a whole health from 15 m/s on, in both so far. All these numbers are starting values.

**A ride that jumps over another one does not touch it.** Boxes have a height, so two rides only crash if neither is above the other. One that lands on another is pushed off it sideways, by up to half of its width. On a slope steeper than about 18 degrees, one ride can drive into the end of another without a crash, since the boxes do not lean.

**All rides of one kind have one size**, because a client only knows the kind. So does another zone: to learn the size, it has the universe make rides until one has that kind, 1,000 at most. A kind that a universe makes more rarely than that can be missed. Then nobody of the other zone crashes with such a ride, nor brakes for it.

**When two zones each own one of the rides**, the zone of the ride with the lowest ID decides for both. It pushes its own ride at once, and sends the other one's zone where the crash left that ride, until it is answered, as it does for a hit. When the store has no record of the ride, since nobody drove it yet, the push goes to the zone that last showed it. When no zone has shown it for 1 s, the push is dropped.

1. The picture of the other ride is one or two ticks old, so the zone takes the ride to have gone on straight since then, for 250 ms at most.
2. The push arrives a few ticks after the crash. The ride then goes to where it would be if its own zone had decided: what its driver did in between does not count.
   It may have met others on that way, so those crash with it too.
3. After 1 s, a push is answered but moves nothing. Nobody would know where it comes from.
4. Until its zone shows the push, a ride that was pushed goes on from there in the zone that decided too. So who drives behind hits it where it is, and not where the late picture has it. If a ride comes from a third zone that pushed it too, this guess is wrong, and all wait for the next picture.
5. When something else pushed the ride that the other zone did not see, both count: the push then changes its place and its speed by as much as the crash did.

| Precaution | Without it |
| --- | --- |
| No other decision between the two before the answer | The ghost still shows the crash, and it counts again |
| After the answer, only states of the ghost from then on count. The zone goes by its own clock, plus 2 ticks because clocks differ | An older state shows a crash that is over |
| A push says which state of the other ride it was decided from. A ride ignores one from before the last push by the same ride | A repeated push counts twice, and so does a new one after a server crash |
| A ride that a server loads ignores what was decided from a state before that | A late push counts again, since nobody saved which ones the ride took |
| What is waited for goes with the ride when it changes zone, and so does the tick of its last push | The next zone decides, or takes, the same crash again |

The design accepts six limits:

- When the server that decides dies, its own ride goes back to its last save, so its push can be gone while the other ride keeps its own.
- A push that the dead server left on its way can arrive during the next contact of the two rides. The first ride is then pushed twice.
- When the server of the other ride dies, that ride can miss a push. If the two still touch, they are pushed once more.
- When a push takes more than 1 s, only one of the two rides is pushed. With a tenth of the messages lost, that is less than once in a thousand crashes.
- Two rides that stay pressed together at an angle are pushed once per answer, about every 5 ticks, and not at every tick as in one zone. They end up elsewhere than in one zone, 2.5 m away in half of the crashes and 14 m in one out of ten.
- What the target meets before the push arrives is only known to its own zone. Three rides in a row at 100 km/h can go through each other when a push takes 150 ms.

The traffic brakes for the rides of players in the other zone, and for those that stand there, as long as they are within 150 m of the line. Rides of the traffic keep apart on their lanes, also across zones. One that was pushed off its lane can still go through the traffic of the other zone.

The models are `proofs/crash` for two rides, and `proofs/pile-up` for several that run into the same one.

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

For now, the test page asks the simulator for the names of the kinds and the stances, at `/names`. They have no version yet: the versioned table replaces them.

A missing entry shows a default model and counts as an error. The table for an existing game would live outside this repository.

## Animations

The server decides when something starts, who wins and where everyone ends up. Clients decide how it looks in between.

| Family | Examples | Duration | What the server sends |
| --- | --- | --- | --- |
| Movement | Walk, run, drive, fall | None | Position, speed, stance and how a ride leans, continuously. The client picks the animation that fits |
| Action | Open a door, reload, pull a driver out | Fixed, one per ID | Action ID, start tick, starting position |

**One ID, one duration.** A version that lasts longer or shorter gets another ID.

**Long interactions are split into phases.** The part that depends on the situation, such as running to the car, is movement and takes as long as it takes. Only the short gestures are actions.

```toml
version = 1

[[interaction.carjack.phase]]
movement = "driver_door"
give_up_after = 100       # ticks, so 5 s

[[interaction.carjack.phase]]
action = "pull_driver_out"

[[interaction.carjack.phase]]
action = "get_in"

[action.pull_driver_out]
duration = 36             # ticks, so 1.8 s
ends_at = [1.2, 0.0]      # meters from the door
moments = { door_open = 12, driver_out = 28 }
```

- **Every time is a whole number of ticks.** The server and the clients have nothing to round, so they cannot disagree.
- **`ends_at` turns with the car, not with the map.** The first number goes away from the door, so it is negative for someone who gets in. The second one goes to the left, with one's back to the car.
- **The version goes up with every change.** A server and a client with the same version read the same sheet. An action ID only means something within one version.
- **A mistake stops the start-up.** The zone server reports every mistake of a sheet at once.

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

Two habits make these cases rare:

- **The sheet starts from the real animation.** Measure it, and write its length in ticks. When two games differ, the sheet follows the one that matters most.
- **The client adjusts the speed, up to 15%.** An animation of 2.0 s played 11% faster fits in 1.8 s. It does so between two key moments, so that the door opens on the right tick. Beyond 15%, the cases above apply. The limit is a starting value, to correct by eye.

## Simulation and performance

Two test benches, because one cannot do both jobs: replaying a bug exactly, and measuring a real load.

| Bench | How it runs | What it proves |
| --- | --- | --- |
| Replay | All zones in one program, simulated clock and network, injected failures. Same seed, same run | No entity lost or duplicated |
| Load | The real programs, the real NATS, 10,000 bots | Tick time, memory, network |

Across several machines, a fixed seed replays the bots’ decisions, not the exact order of messages. Hence the first bench, with [turmoil](https://docs.rs/crate/turmoil/latest) or [madsim](https://docs.rs/crate/madsim/latest).

**The map** comes from OpenStreetMap: Montpellier and its surroundings. It has a dense center, countryside, the A9 highway and an airport. OpenStreetMap must be credited, and a derived map is shared under the same license ([ODbL](https://www.openstreetmap.org/copyright)).

The importer keeps a square of 15.5 km, north of the coast. Its map is flat, because OpenStreetMap has no ground heights. Its navigation mesh takes 6 to 7 minutes to build on 4 cores. So `map prepare` builds it ahead, into one world file with the shapes and the lanes that cars will take. The importer makes a lane for each direction of a street, and a turn for each way through a junction. A zone server loads that file in about 4 s and needs 1.8 GB of memory for it. Without it, the server would not be back within 10 s of a crash.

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
- Loss of a zone server, then the coordinator, a gateway, a slow module and NATS, then a whole machine.
- Growth: the same players with twice the zone servers.

**The measurements**, exposed to Prometheus and shown in Grafana:

| Measurement | Starting limit |
| --- | --- |
| Saved entities lost, or any entity duplicated, crashes included | 0, no tolerance |
| How far the world goes back after a crash | Under 6 s |
| Zone back after losing its server | Under 10 s |
| Players carried by twice the zone servers | At least 1.7 times as many |
| Tick time, 99% of ticks | Under 35 ms, out of 50 available |
| Zone crossings per bot per minute | Tracked per profile |
| Bounces: back in its old zone within 5 s | Under 1% of crossings |
| Ghosts per real entity | Under 0.5 |
| Reconnection after losing a gateway | Under 2 s |
| Bandwidth per player | Under 1 Mbit/s |

The network will probably be the first limit. With 100 visible entities, 40 bytes each and 20 updates per second, a player receives 0.64 Mbit/s. For 10,000 players that is 6.4 Gbit/s, or 640 Mbit/s per gateway with ten gateways.

**The harness.** The program `bench` of the simulator feeds both benches from one kind of file, a recording: when players come, where they want to go, when they leave. A recording never says where they are, because that is for the server to decide. It is made up, or taken from a running zone by a program that stands between the gateway and the zone server. A scale of 0.5 plays half of the crowd, for a small machine.

| Command | What runs | What it measures |
| --- | --- | --- |
| `bench netcode` | The code of the zone and of the gateway, on a simulated clock and bad connections | What each player sees |
| `bench drive` | The same, with players at the wheel. Each client has a physics engine that the zone knows nothing of | How far the client and the zone are apart, and what the others see |
| `bench zone` | One zone alone, as fast as it can | Tick time, and a fingerprint that shows that an optimization changed nothing |
| `bench live` | Running programs, in real time | The same as `netcode`, with real sockets |
| `bench bus` | A real NATS server, loaded as zones do | Time to arrive, and what is lost |

**A wrong guess fades.** When a new state puts an entity elsewhere than where it was drawn, the client keeps the gap between the two and lets it fade, with a time constant of 100 ms. So jumps become rare, except for someone fast who stops dead while a state is lost. For a moment, an entity is a little away from where it really is: 0.35 m at most around a corner of 8 m at 6 m/s, with a state lost. A gap that is too large for a wrong guess is shown at once: the world has put the entity elsewhere. This is the usual way: [state synchronization](https://gafferongames.com/post/state_synchronization/) keeps the same kind of gap, and [Unity](https://docs.unity3d.com/Packages/com.unity.netcode@6.5/manual/interpolation.html) goes on for a third of a second.

**What a player sees.** A simulated player draws 60 pictures per second by the rule of the page, and each is compared with what the zone had at that instant of the world. It only looks at the others: the page guesses its own player from the keys, and that rule is not in the harness.

| Measurement | How | Starting limit |
| --- | --- | --- |
| Jump | Between two pictures, an entity goes more than half as far again as its real speed allows, or goes backward | 99% of pictures under 5 cm, and at most 1 of 25 cm per minute for each entity |
| Freeze | It moves in the world, and stands still on screen for 100 ms or more | 0.3 s at most |
| Jitter | The velocity on screen less the real one, and the states that arrive off beat | Tracked |
| Error | From where the zone had it to where it is drawn | Tracked |
| Missing | Those less than 50 m away who are not on screen, counted once per second | Under 1% |
| Silence | The time without a newer state. It shows a world that stops | 0.5 s at most |

The first test is players at a constant speed: they must be seen at that same speed. A shot arrives in the tick when it is fired, so nothing flies: fast players stand in for projectiles, up to 100 m/s.

**What a physics engine makes of it.** In `bench drive`, each client moves its ride with Rapier: a body on four springs, tires that slip, 120 steps per second. The zone has only its limits and its upright boxes. There are seven courses: flat, hills, bumps, jumps, swerves, walls that the drivers scrape along, and one where half of them go the wrong way. Another ride is drawn by the rule for a driver, up to 200 ms ahead of the newest state. The figures below are for 8 drivers on all seven, 160 minutes at the wheel for each connection.

| Connection | The zone is late | Others see a ride away from where it is | On the jumps, they see it too high or low, and lean wrong, 99% below | It shakes on their screens | A crash moves the client’s own ride | Crashes felt that the zone does not decide | Put back, per minute |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `perfect` | 50 / 50 ms | 0.17 / 0.30 m | 0.14 m, 5° | 0.1 / 4.7 m/s | 0.7 / 1.2 m | 6% | 0.08 |
| `fiber` | 50 / 50 ms | 0.13 / 0.37 m | 0.19 m, 6° | 0.1 / 3.7 m/s | 0.8 / 1.4 m | 4% | 0.09 |
| `wifi` | 59 / 93 ms | 0.23 / 0.94 m | 0.38 m, 9° | 0.5 / 8.8 m/s | 0.6 / 1.9 m | 4% | 0.08 |
| `mobile` | 101 / 144 ms | 0.34 / 0.98 m | 0.61 m, 11° | 0.8 / 9.4 m/s | 0.5 / 2.5 m | 5% | 0.07 |
| `poor` | 169 / 251 ms | 1.92 / 4.16 m | 1.00 m, 24° | 3.6 / 26.2 m/s | 1.4 / 6.8 m | 19% | 0.13 |
| `narrow` | 93 / 101 ms | 0.26 / 1.04 m | 0.44 m, 11° | 0.4 / 8.5 m/s | 0.5 / 1.8 m | 7% | 0.08 |

Half of the values are below the first figure, and 99% below the second one. Each is the median of the 21 runs, or of the 3 on the jumps.

- **Alone, a driver is never put back**, in 42 minutes on all courses and connections. The zone usually has the ride within 1 cm of the way that it went, and within 10 cm on hills and bumps. In the air it is within 20 cm. It is up to 0.7 m off while it goes on for a late motion.
- **Crashes are where the two disagree.** A client then moves its own ride by less than 1 m, on a poor connection by 2 m, and in the worst cases by much more. Of the times that the zone moves a ride for a crash, its own client had not felt it in 35% on `perfect` and 59% on `mobile`: each one sees the others where they were.
- **A poor connection is not good enough** for others at the wheel: a client looks 200 ms ahead at most, and the round trip takes longer.
- **A jump looks as it is.** Before the height was on the wire, others saw a ride that flies up to 1.5 m too low, on any connection.
- **A ride that climbs onto another one may be put back.** The engine of the client can lift it further than the zone allows without a crash. This was 18 of the 84 times that the zone refused a motion, in 16 hours at the wheel.

This does not say how another physics engine would do, nor how it feels to a player.

**Improving continuously.** The load bench runs five times per scenario and keeps the median. A result more than 5% worse fails the test. To iterate, `/pstack:poteto-mode` has two playbooks made for this: `perf-issue` finds the cause of a slowdown, `hillclimb` improves one number step by step.

## Proofs

Tests check the cases someone thought of. Proofs check every case within a stated bound, which is what lost messages and racing threads call for.

| Question | Tool | When |
| --- | --- | --- |
| Can messages between servers arrive in an order that breaks the protocol? | TLA+ | Now, in `proofs/` |
| Can two threads of one program race? | Loom for small pieces, Shuttle for larger ones | Shuttle, now, for the threads that walk the players of a zone |
| Does this function hold for every input? | Kani | Geometry, epochs, decoding |
| Does it hold for any number of zones, with no bound? | Lean 4 | Only if a bounded check is not enough |

Nineteen designs are already checked:

| Design | What holds | Checked for |
| --- | --- | --- |
| Handover | An entity is never duplicated, never lost, never stuck, even when messages are lost, repeated or reordered, and when servers crash or get cut off. A player who enters does not come twice either | 3 zones, 2 handovers, 2 failures |
| Lease of a zone | Two servers never run one zone, even when messages to the store are late, lost or in another order | 2 servers, 2 questions on their way for each, 6 steps of time |
| Group | Two servers never simulate members of one group, and nobody is duplicated, lost or stuck, while entities join and leave, messages come late or twice, and a server crashes | 3 zones, 2 entities, 2 handovers, 2 joins or leaves, 1 failure |
| Map switch | Two zones never use different maps, and nobody waits forever, even if the coordinator dies or there are two | 3 zones, 2 new maps, 11 steps of time |
| Gateway | A player never sees the past, no input counts twice, one connection controls the entity, and the player gets control back after a crossing, a dead gateway or a crash | Any number of zones, 2 crossings, 1 crash, 2 connections, 1 shot |
| Connection | A player is only put out by another device, even when the clock of a gateway is wrong, when the gateway forgets the session, or when the entity leaves and comes back | One device: 3 connections and 1 crash, or 2 connections, 1 crash, 1 departure and 1 forgotten session. Two devices: 2 connections, on one gateway or two |
| Intention | A module ends up with exactly one outcome, and the character carries it out at most once, even when messages are lost, repeated or late, the character changes zone, its server crashes and the module restarts. Whatever a zone says about it is true | 3 zones, 2 changes of zone, 1 crash, 1 restart |
| Memory in the stream | A module without a database that restarts knows every intention that the bus held, sends nothing before that, and takes silence for an answer only when it is real | 2 intentions, 2 restarts |
| Level of a case | A module without a database that restarts knows how bad an open case is, however long ago it became so | Reads 4 steps back, notes every 2, down for 2, 3 restarts, 14 steps |
| Hits | A shot never counts twice, even when messages are lost or repeated, when two zones shoot at the target, when it changes zone, or when a server crashes. The zone of the target deals with every shot, unless a crash takes it back or the target is gone for good. No hit is sent for ever. The same for a character, which the store does not know until it first changes zone | 2 shots from one zone: 2 moves, 1 crash on each side, 1 removal. From two zones: 1 move. No hit sent for ever: 1 shot with all of that, or 2 shots, 1 move, 1 crash of the target’s zone, 1 removal. For a character that stays: 2 shots from two zones, 1 crash of each, 1 removal. For one that changes zone: 1 shot, 2 moves, 1 crash on each side, 1 removal, or 2 shots with no crash of the shooter’s zone |
| Driving | A motion from before a correction never undoes it, even after a crash of the server. Once the player stops, the client and the zone have the ride at the same place | 3 motions, 3 decisions of the zone |
| Crash of two rides | One contact never pushes a ride twice, no ride is pushed alone, and every contact ends, even when messages are lost, repeated or late, or when a ride changes zone. The model has no clock: for it, a push that takes 1 s or more was dealt with. When the server that decides dies, two limits are accepted, and one more when the other server dies, see [Crashes](#crashes) | 2 contacts, 1 change of zone, and 1 crash of either server or rides that part by themselves |
| Pile-up | When several rides run into one ride of another zone, every push counts once, and none undoes another. A zone does not decide a crash that a push it knows of has ended | 2 rides that push: 2 crashes and 1 change of zone, or 2 crashes and 1 crash of the other server, or 3 crashes in one zone |
| Traffic on a shared lane | Two rides are never at the same place on a lane that two zones share, even when each sees the rides of the other late, messages arrive in another order or not at all, and both servers die. A ride that enters the lane gets to its end, unless a server that drives it dies | 2 rides that cross, 1 that a new server places, 1 crash of each server |
| Traffic when the map changes | Two rides are never at the same place on a lane while its halves go from one zone to another, even when each zone gets there at another moment and sees the others late. A zone that drives on a half knows every ride there, but for those that have just crossed the cut. A ride gets to the end of the lane. If a server dies once everyone is done with the last map, or while the map changes, nobody gets stuck. In the second case two rides can be at one place, which is accepted | 2 rides that cross, 4 places, 1 change of map. With 2 zones: one half given, both exchanged, one half given and back, and 1 crash. With 3 zones: either half given |
| Ride that crosses | A ride changes zone with its driver. It is never there twice, it is always where its driver is, and it is never lost, crashes included | 3 zones, 2 players who take turns, 3 crossings, 2 crashes |
| Choosing a state | A transition leads where it says. Scores leave alone the states that its sequence goes through, and choose again there once it is over. A state that still runs does not start over. A finished state is replaced at the next step, unless something else leads elsewhere, a better state further up wins, or a sequence that crosses it is not over. A better state wins, unless a sequence keeps the active one. The character always does something if anything is open, and settles while nothing changes around it and no task ends | A tree with two groups that take the best score, one inside the other, and events. A tree with one group, events on two levels and two conditions. 11 sets of closed states, one event or condition at a time |
| Interrupting a character | A sequence goes to its end unless something new happens. A condition leads at once when it starts to hold, unless one before it did so or waits. It leads once, unless its sequence was cut or failed. A brief pause does not start it again. Once it has stopped, the character is not busy with it any more. A state that failed leaves room for the next best one, then comes back | 2 conditions, 1 event, a sequence of up to 3 states, a failure that lasts 3 steps, a move at any step |
| Saving a character | No task of a character starts or ends twice, and none is skipped. After a move or a crash, the AI goes on as if the character had only paused since its save. When the tasks of its active states have changed, it starts again from the top | 4 ticks, 2 saves, 1 move, 1 crash. With a change of AI: 3 ticks |
| Short memory | The order and the repetition of what a character learns change nothing, and a rumor never replaces something surer | 3 subjects, 3 traces, room for 2 |

Threads that share work inside one program are checked too. The threads of a zone server give the same places as one thread, and the tick never waits for one of them. The skill `shared-threads` says which orders are tried.

Each model also has broken variants, such as a handover without acknowledgment, and the checker catches every one of them. A pass covers the design, not the code: the replay bench covers the code. Tests already do part of it for the AI: every situation of the tree in the model, with the same count and without the conditions that lead somewhere, every sequence of 4 ticks for a simple AI that is moved, saved and crashed, and one story of 30 ticks on each of 2,000 random trees. On 5,000 others, every step is compared with the rules above, written a second time in the test. On 20,000 more, with conditions on any state, a character settles while nothing changes around it and no task ends. On 6,000 more, a character goes back to what a new one does once every condition has stopped, and on as many, conditions that hold for ever all have their turn, then the character rests. On 6,000 more, a character never forgets the best state of a group that it stays in.

## Project rules

They live in [rules.md](rules.md).

## To decide

- [ ] **After a crash, the world and the database can disagree.** A player has paid, and the car that appeared half a second before the crash is gone. Leading option: the zone publishes how far it went back, and each module puts its own things back.
- [ ] **Login and encryption.** Anyone who reaches a gateway can take any entity, and packets travel in clear. Leading options: a ticket from a login service with our own packets over UDP, or QUIC, which encrypts by itself. Settle it before anyone from outside can connect.
- [ ] **Losing one NATS machine can stop zones.** Electing a new leader can take longer than the 3 s after which a zone server stops. Either the 3 s and the 5 s of the lease grow, which leaves less of the 10 s to recover, or those zones stop and load again. Measure it on the key-value store first.
- [ ] **A wrong clock and a late packet.** If the clock of a gateway is wrong, a packet more than a second late can still put a player out. This closes when the store gives the numbers of the connections.
- [ ] **Size of a group.** It starts at 100. The load bench confirms or lowers it: one fight grows from 25 to 50, 100 and 200 players, until 99% of ticks no longer fit in 35 ms.
- [ ] **Planes, later.** They share the zones of the ground for now. A separate air layer comes back if many players fly.
- [ ] **Crowds.** How many entities can a player see at most? That number sets the bandwidth and the cost of the concert. In the prototype, a fighter has up to 440 players within 300 m. 1 Mbit/s shows about 200 at every tick, or 800 that take turns. Beyond that, some of those nearby are missing: 17% of those within 50 m, with 2,000 players in a circle of 80 m.
- [ ] **Long paths.** A path over 300 m takes about 0.1 ms, but one over 7 km takes about 25 ms, half a tick, and up to 240 ms. Leading option: follow the road graph from far away, and the navigation mesh for the last few hundred meters.
- [ ] **How long the bus keeps events.** A module that is down for longer misses some. The time must be far above the longest lifetime of an intention.
- [ ] **Intentions reach every zone server.** Adding a server does not share that work. The load bench says whether it matters. If it does, the bus can send each intention only to the zones that need it.
- [ ] **Name of the universe.** “Modern urban” is provisional.
