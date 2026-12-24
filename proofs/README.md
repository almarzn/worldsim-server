# Proofs

```bash
proofs/check.sh
```

It needs Java 11 or later, downloads the TLA+ checker once, and takes about a minute. To check one model, name it: `proofs/check.sh handover`. Every design must hold, and every broken variant must fail: a check that cannot fail proves nothing.

## Designs, with TLA+

| Model | In plain words | Explored |
|---|---|---|
| `handover/` | An entity moving between zones is never duplicated, never lost and never stuck, even when messages are lost, repeated or reordered. When a server crashes or gets cut off, another one brings the entity back from the store | 3 zones, 2 handovers, 2 failures |
| `group/` | Two servers never simulate members of one group. Nobody is duplicated, lost or stuck, while entities join and leave groups, messages arrive late or twice, and a server crashes in the middle | 3 zones, 2 entities, 2 handovers, 2 joins or leaves, 1 failure |
| `ai-save/` | A character is saved, changes server and comes back after a crash. No task starts or ends twice, none is skipped, and its AI goes on like that of a twin who never moved | 4 ticks, 2 saves, 1 move, 1 crash |
| `memory/` | What a character learns can arrive late, twice or in any order: it remembers the same things, and a rumor never replaces something surer | 3 subjects, 3 traces, room for 2 |
| `layout-switch/` | All zones switch to the new map at the same tick, or all keep the old one. Nobody waits forever, even if the coordinator dies | 4 zones |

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
| `broken-start-again` | A new server resumes the active task | What the task did when it started happens twice |
| `broken-two-ticks` | The AI and the world are saved at the same tick | The AI does again what is already done |
| `broken-no-result` | The record holds the results not yet acted on | The character stays on a finished task |
| `broken-no-hold-saved` | The record says which state a transition chose | Scores undo the transition after a move |
| `broken-no-memory` | The record holds the short memory | The character forgets by crossing a border |
| `broken-older-save` | The store refuses a save older than the one it holds | A late copy takes the record back in time |
| `broken-no-hold` | Scores leave a state alone when a transition chose it | The transition is undone at once |
| `broken-latest-wins` | Of two traces about one subject, the surer stays | A rumor erases what was just seen |
| `broken-no-tie-break` | Equally sure traces are settled by time, then content | The first to arrive wins |
| `broken-drop-last` | Without room, the least sure subject goes | The last to arrive goes |
| `broken-message-only` | The verdict is a stored key, written once | Two zones run different maps |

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

The `ai-save` model stands on the handover model: it takes for granted that one server at a time simulates the character. It adds two limits:

- "Once" is about the life that the store kept. After a crash, the character and what it did to its zone go back together to the last save, then go on. An event that had already left for the bus can be sent again: that gap is open, under "To decide" in the architecture.
- The universe must keep its side: `resume` repeats nothing that `enter` did, and a record takes the AI and the world at the same tick. No zone server exists yet to check it on.

It also passes with 2 moves and 2 crashes, 6.4 million states. That run takes over a minute, so it is not part of the check.

A pass covers the design within these sizes. It says nothing about the code: the replay bench does that.

To see a failure step by step, or a chart of the states, use `/pstack:statechart`.

## Code

`core/tests/ai/exhaustive.rs` plays the story of `ai-save` on the real code: every sequence of 4 ticks, with a save, a move, a crash or nothing before each one, for both kinds of AI. `core/tests/ai/memory.rs` does the same for the order of a fixed set of traces.

None of the tools below is set up yet. `/pstack:create-formal-verification-skill` does it when a crate needs one.

| Question | Tool | Command |
|---|---|---|
| Can threads interleave in a bad order? Small, lock-free pieces | [Loom](https://docs.rs/loom) | `RUSTFLAGS="--cfg loom" cargo test --release --lib` |
| The same, for something too large for Loom | [Shuttle](https://docs.rs/shuttle) | `cargo test`, with `shuttle::check_random` in the test |
| Does this function hold for every input? | [Kani](https://model-checking.github.io/kani/) | `cargo kani` |
| Does it hold for any number of zones, with no bound? | [Lean 4](https://lean-lang.org) | Only if a bounded check is not enough |

- Loom and Shuttle only see their own types. Import atomics, locks and threads through one module that switches between them and `std`.
- Loom tries every order, so keep a test to two or three threads. Shuttle picks orders at random: a pass is evidence, not proof.
- Kani does not check threads.
