---
name: zone-protocols
description: Check the protocols between servers with their TLA+ models. Use before and after any change to handovers, ghosts, epochs, acknowledgments, snapshots, crash recovery, leases, the zone map switch, the coordinator, gateways, player connections, the order of input and states, intentions or their outcomes, in the code or in docs/architecture.md.
---

# Zone protocols

Six protocols can lose, duplicate or separate entities, cut a player off, or carry out an intention twice, in ways a test rarely reaches. Each has a model in `proofs/`.

| Model | Promise | Design it follows |
|---|---|---|
| `proofs/handover/Handover.tla` | Never duplicated, never lost, never stuck, crashes included | "Crossing a border" and "When a zone server dies" in `docs/architecture.md` |
| `proofs/group/Group.tla` | Two servers never simulate members of one group, and nobody is duplicated, lost or stuck, a crash included | "Groups stay together" |
| `proofs/layout-switch/LayoutSwitch.tla` | Two zones never use different maps, nobody waits forever | "Switching maps at the same instant" |
| `proofs/gateway/Gateway.tla` | Input counts once and in order, the screen never goes back, the player gets control back | "Gateways" |
| `proofs/connection/Connection.tla` | Only another device puts a player out | "Gateways" |
| `proofs/intention/Intention.tla` | One outcome for each intention, carried out at most once, and no zone says something false | "Bus" and "Intentions" |

## Run

```bash
proofs/check.sh            # all, about ten minutes
proofs/check.sh handover   # one
```

`ok` on a design means the promise holds for the sizes in its `.cfg` file. `ok` on a broken variant means the checker still catches it. `OPEN` is a known gap in the design. Read a failure with `/pstack:statechart`.

## Change a protocol

1. Change the model first, and run it.
2. If you add a precaution, add a switch for it and a `broken-*.cfg` that turns it off. Its first line names the promise it breaks, such as `\* expect: NeverLost`.
3. Change `docs/architecture.md` so that it says the same thing as the model.
4. Change the code. One step in the model is one indivisible step in the code.
5. Prove the code on the replay bench. The model does not cover it.

## When a design fails

Tell the story in the server's words, step by step: which zone, which message, what went wrong. Then decide which one is wrong:

- **The model does something the servers cannot do.** Fix the model, and say why it was wrong.
- **The servers can do it.** It is a bug in the design. Report it before you change anything.

Never remove a promise, a message loss or a zone to make a run pass.

## Coverage

| Model | Code | Compared at |
|---|---|---|
| `Intention.tla`, the module side | `world-messages/src/open_intentions.rs` | `92b3732` |
| `Intention.tla`, the zone side | `Intention::duty_at` and `Intention::end_forgotten_at` in `world-messages/src/message.rs`, run by `bus/tests/intentions.rs` | `92b3732` |
| `Gateway.tla`, the gateway side, without shots nor crossings | `gateway/src/lib.rs`, `gateway/src/round.rs` | `6c6c4d3` |
| `Connection.tla` | `from_player` and `raise` in `gateway/src/lib.rs`, `hear` and `controller` in `gateway/src/round.rs` | `6c6c4d3` |
| `Gateway.tla`, the zone side, without shots nor crossings | `zone-server/src/simulation.rs` | `01d1f21` |

`Gateway.tla` does not know yet that a connection takes over with its first input, nor that the gateway tells the earlier one it was replaced. Only the tests in `gateway/tests` cover that.

No other code implements these protocols yet. When it does, list here the files and functions each model describes, and the commit at which you last compared them. If a listed file changed after that commit, compare again before you trust a pass.
