# Proofs

```bash
proofs/check.sh
```

It needs Java 11 or later, downloads the TLA+ checker once, and takes less than a minute. Every design must hold, and every broken variant must fail: a check that cannot fail proves nothing.

## Protocols, with TLA+

| Model | In plain words | Explored |
|---|---|---|
| `handover/` | An entity moving between zones is never duplicated, never lost and never stuck, even when messages are lost, repeated or reordered. When a server crashes or gets cut off, another one brings the entity back from the store | 3 zones, 2 handovers, 2 failures |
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
| `broken-message-only` | The verdict is a stored key, written once | Two zones run different maps |

"Lost" has a precise meaning here. Until something fails, a server always holds the entity. After a failure, the entity always comes back, unless it is a passer-by who never crossed a border: nothing was saved, and a new one takes its place.

The handover design also passes with 3 handovers. That run takes about four minutes, so it is not part of the check: change `MaxHandovers` in `design.cfg` to repeat it.

The handover model takes two things for granted, and the code must provide them:

- The store never forgets a save it accepted. That takes three copies on three machines.
- A zone is given to one new server at a time, and only once the old one has stopped. That takes the assignment key and the lease described in the architecture.

A pass covers the design within these sizes. It says nothing about the code: the replay bench does that.

To see a failure step by step, or a chart of the states, use `/pstack:statechart`.

## Code

Nothing here yet, because there is no code. `/pstack:create-formal-verification-skill` sets one up when a crate needs it.

| Question | Tool | Command |
|---|---|---|
| Can threads interleave in a bad order? Small, lock-free pieces | [Loom](https://docs.rs/loom) | `RUSTFLAGS="--cfg loom" cargo test --release --lib` |
| The same, for something too large for Loom | [Shuttle](https://docs.rs/shuttle) | `cargo test`, with `shuttle::check_random` in the test |
| Does this function hold for every input? | [Kani](https://model-checking.github.io/kani/) | `cargo kani` |
| Does it hold for any number of zones, with no bound? | [Lean 4](https://lean-lang.org) | Only if a bounded check is not enough |

- Loom and Shuttle only see their own types. Import atomics, locks and threads through one module that switches between them and `std`.
- Loom tries every order, so keep a test to two or three threads. Shuttle picks orders at random: a pass is evidence, not proof.
- Kani does not check threads.
