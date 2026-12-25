# Proofs

```bash
proofs/check.sh
```

It needs Java 11 or later, downloads the TLA+ checker once, and takes about ten minutes. To check one model, name it: `proofs/check.sh handover`. Every design must hold, and every broken variant must fail: a check that cannot fail proves nothing.

## Protocols, with TLA+

| Model | In plain words | Explored |
|---|---|---|
| `handover/` | An entity moving between zones is never duplicated, never lost and never stuck, even when messages are lost, repeated or reordered. When a server crashes or gets cut off, another one brings the entity back from the store | 3 zones, 2 handovers, 2 failures |
| `group/` | Two servers never simulate members of one group. Nobody is duplicated, lost or stuck, while entities join and leave groups, messages arrive late or twice, and a server crashes in the middle | 3 zones, 2 entities, 2 handovers, 2 joins or leaves, 1 failure |
| `layout-switch/` | All zones switch to the new map at the same tick, or all keep the old one. Nobody waits forever, even if the coordinator dies | 4 zones |
| `gateway/` | A player's connection follows its entity. No input is applied twice or out of order, an old connection never takes control back, the screen never goes back, and control returns once failures stop | Any number of zones, 2 crossings, 1 crash, 2 connections, 1 shot |
| `connection/` | A player who changes gateway is never put out by a connection of its own, even when the clock of a gateway is wrong. A connection known to have had the entity never takes it back from the device of another player | 3 connections and 1 crash with one device, 2 connections with two |
| `intention/` | A module ends up with one outcome for each intention, and nobody carries that intention out twice or after the module gave up. Whatever a zone says about it is true, even late | 3 zones, 2 moves, 1 crash, 1 restart |

Each variant removes one precaution:

| Variant | What it removes | What goes wrong |
|---|---|---|
| `broken-no-freeze` | The sender stops simulating when it sends | Two zones simulate the entity |
| `broken-no-epoch-check` | An old handover is ignored | A repeated message creates a second copy |
| `broken-no-ack` | The sender keeps its copy until the acknowledgment | No server holds the entity any more |
| `broken-no-resend` | The handover is sent again | One lost message freezes the entity for good |
| `broken-no-store` | A new server loads the entities of the dead one | The entity vanishes |
| `broken-save-later` | A zone saves an entity before it simulates it | The replacement loads what another zone already has |
| `broken-late-snapshot` | The store refuses a save from a former owner | The entity goes back to a zone that no longer has it |
| `broken-same-epoch` | Loading an entity gives it a new epoch | A late handover creates a second copy |
| `broken-no-stop` | A server that is cut off stops by itself | The old and the new server both simulate |
| `broken-load-only-missing` | A server also loads over an older, frozen copy | One lost answer freezes the entity for good |
| `broken-no-marker` | A removed entity leaves a marker in the store | A late handover brings it back |
| `broken-zone-per-entity` | The zone is written once, in the record of the group | A crash splits the group between two servers |
| `broken-join-from-afar` | A server only joins groups that it simulates itself | Two zones simulate the entity |
| `broken-leave-too-early` | A group leaves once every write about its members is answered | Two zones simulate the entity |
| `broken-no-version-check` | The store refuses a write based on an old version | A repeated message creates a second copy |
| `broken-same-version` | Loading an entity gives its record a new version | A late write creates a second copy |
| `broken-leave-half-loaded` | A new server loads every member before the group leaves | The store accepts a write from a former owner |
| `broken-load-once` | A server goes on loading what the store puts in its groups | An entity is never simulated again |
| `broken-keep-old-copy` | A group that comes back replaces the old copy | Two zones simulate the entity |
| `broken-message-only` | The verdict is a stored key, written once | Two zones run different maps |
| `broken-no-packet-number` | The zone ignores a packet that is not newer | A repeated packet is applied twice |
| `broken-forget-input` | A handover carries the last input | The next zone applies a packet again |
| `broken-accept-old-packet` | After a crash, a packet sent before is ignored | The new server applies it again |
| `broken-forget-load` | A handover carries the tick of the last load | The same, one crossing later |
| `broken-no-connection` | The zone ignores an earlier connection | Two connections control the entity |
| `broken-old-connection` | A new server reads the connection number in the store | An old connection takes control back |
| `broken-no-shot-number` | The zone ignores a shot already fired | A shot counts twice |
| `broken-new-shot-number` | A shot keeps its number on a new connection | A shot counts twice |
| `broken-accept-old-shot` | After a crash, a shot fired before is not fired again | A shot counts twice |
| `broken-shot-sent-once` | A shot is sent until it is answered | A shot is lost without an answer |
| `broken-answer-frozen` | A frozen entity takes no input | A shot is answered but never fired |
| `broken-send-frozen` | A zone only sends what it simulates | The screen goes back |
| `broken-late-clock` | The receiver starts after the tick of the freeze | The screen goes back |
| `broken-show-last-arrived` | The client only shows a later tick | The screen goes back |
| `broken-look-once` | A gateway that hears nothing reads the store again | The player never gets control back |
| `broken-dead-gateway` | A client that hears nothing changes gateway | The player never gets control back |
| `broken-only-clocks` | A connection that the zone never had takes a higher number | The player is put out for no reason |
| `broken-raise-again` | A connection that the zone had does not | Two devices take the entity from each other |
| `broken-raise-for-late` | It only does so for an input sent after the player saw the other in control | A late packet puts the player out |
| `broken-send-first` | A module records an intention before it sends it | A restart forgets the intention |
| `broken-second-counts` | Only the first outcome counts | The module acts twice |
| `broken-two-transactions` | A module acts on an outcome and records it in one transaction | A restart acts twice |
| `broken-ack-first` | A module acknowledges an outcome once it is recorded | A restart loses the outcome |
| `broken-wait-forever` | Silence after the deadline counts as expired | The intention stays open for good |
| `broken-no-catch-up` | A module reads what the bus holds before it counts silence | An outcome that was there is ignored |
| `broken-no-margin` | A module waits a while after the zones have stopped | A zone carries out what the module gave up on |
| `broken-no-deadline-check` | A zone carries nothing out once its time is over | The same |
| `broken-drop-others` | A zone keeps an intention for a character that it does not have | The character arrives, and nobody carries it out |
| `broken-read-once` | A new server reads the recent intentions again | Nobody carries it out |
| `broken-no-memory` | The state of the character says how the intention ended | It is carried out twice |
| `broken-forget-early` | It says so until the module has stopped waiting | It is carried out twice |
| `broken-forget-at-deadline` | It says so until the deadline has passed on every clock | A zone says that something done has expired |
| `broken-late-expired` | A zone ends nothing once the deadline has passed | The same |
| `broken-publish-first` | A zone saves the character before it publishes the outcome | A crash undoes what the module was told |
| `broken-send-once` | A zone publishes the outcome until the bus has it | The module counts expired for something done |
| `broken-silent-heir` | The next server publishes the outcome that it finds in the character | The same |

"Lost" has a precise meaning here. Until something fails, a server always holds the entity. After a failure, the entity always comes back, unless it is a passer-by who never crossed a border: nothing was saved, and a new one takes its place.

The handover design also passes with 3 handovers. That run takes about four minutes, so it is not part of the check: change `MaxHandovers` in `design.cfg` to repeat it.

In `handover/`, what moves is a whole group, seen from outside as one entity. `group/` looks inside. It takes for granted what `handover/` checks: messages are sent again until answered, and a server stops before its zone is given away. It also takes for granted that each member has its record before its group moves.

Two larger runs of `group/` also pass, but they are too slow for the check. They cover everything except "never stuck" and "free to leave":

| Change in `design.cfg` | States | Time |
|---|---|---|
| `MaxFaults = 2` | 5.6 million | 14 min |
| `Entities = {1, 2, 3}`, `Groups = {1, 2, 3, 4}`, `MaxHandovers = 1` | 1.8 million | 6 min |

`broken-leave-half-loaded` never duplicated anyone in the sizes explored. It breaks a stricter promise: the store refuses every write from a former owner.

The handover model takes two things for granted, and the code must provide them:

- The store never forgets a save it accepted. That takes three copies on three machines.
- A zone is given to one new server at a time, and only once the old one has stopped. That takes the assignment key and the lease described in the architecture.

The gateway model takes for granted what `handover/` and `group/` check. The code must also provide two things:

- The store gives each connection a higher number than the one before, and a new server reads the latest one, never an old copy.
- A new server starts at a later tick than the last one of the server it replaces.

After a crash, expired does not always mean that nothing happened. The design accepts it, because an intention names a goal, and carrying it out twice changes nothing. `accepted-expired-but-done` shows the case: like a broken variant, it must fail. With 3 zones, the intention model does not check that an intention always ends.

The gateway model leaves out what a zone does with the last wish of a player who went silent, and two devices that keep taking the connection from each other.

A pass covers the design within these sizes. It says nothing about the code: the replay bench does that.

To see a failure step by step, or a chart of the states, use `/pstack:statechart`.

## Code

Nothing here yet. `/pstack:create-formal-verification-skill` sets one up when a crate needs it.

| Question | Tool | Command |
|---|---|---|
| Can threads interleave in a bad order? Small, lock-free pieces | [Loom](https://docs.rs/loom) | `RUSTFLAGS="--cfg loom" cargo test --release --lib` |
| The same, for something too large for Loom | [Shuttle](https://docs.rs/shuttle) | `cargo test`, with `shuttle::check_random` in the test |
| Does this function hold for every input? | [Kani](https://model-checking.github.io/kani/) | `cargo kani` |
| Does it hold for any number of zones, with no bound? | [Lean 4](https://lean-lang.org) | Only if a bounded check is not enough |

- Loom and Shuttle only see their own types. Import atomics, locks and threads through one module that switches between them and `std`.
- Loom tries every order, so keep a test to two or three threads. Shuttle picks orders at random: a pass is evidence, not proof.
- Kani does not check threads.
