---
name: zone-protocols
description: Check the protocols between zone servers with their TLA+ models. Use before and after any change to handovers, ghosts, epochs, acknowledgments, snapshots, crash recovery, leases, the zone map switch or the coordinator, in the code or in docs/architecture.md.
---

# Zone protocols

Some designs can lose, duplicate or separate entities, or repeat what they do, in ways a test rarely reaches. Each has a model in `proofs/`.

| Model | Promise | Design it follows |
|---|---|---|
| `proofs/handover/Handover.tla` | Never duplicated, never lost, never stuck, crashes included | "Crossing a border" and "When a zone server dies" in `docs/architecture.md` |
| `proofs/group/Group.tla` | Two servers never simulate members of one group, and nobody is duplicated, lost or stuck, a crash included | "Groups stay together" |
| `proofs/ai-save/AiSave.tla` | No task starts or ends twice, none is skipped, and the AI goes on as if the character had never moved | "How the AI talks to a universe" and "When a zone server dies" |
| `proofs/state-tree/StateTree.tla` | Scores never undo a transition, a state that runs does not start over, a result always counts, a better state wins | "Scores depend on the situation and on the person" |
| `proofs/hit/Hit.tla` | A shot never counts twice, and always counts until a crash | "Crossing a border", "Shots" |
| `proofs/hit/Hit.tla` | A shot never counts twice, and counts unless a crash takes it back or the target is gone | "Crossing a border", "Shots" |
| `proofs/hit/Hit.tla` | A shot never counts twice, counts unless a crash takes it back or the target is gone, and is not sent for ever | "Crossing a border", "Shots" |
| `proofs/ai-save/AiSave.tla` | No task starts or ends twice, none is skipped, and the AI goes on as if the character had only paused since its save | "How the AI talks to a universe" and "When a zone server dies" |
| `proofs/state-tree/StateTree.tla` | A transition is followed and not undone, a state that runs does not start over, a result counts, a better state wins, the character never idles beside an open state, and it settles | "A transition holds" and "One step makes one change" |
| `proofs/memory/Memory.tla` | Order and repeats change nothing, a rumor never replaces something surer | "Memory is short" |
| `proofs/layout-switch/LayoutSwitch.tla` | Two zones never use different maps, nobody waits forever | "Switching maps at the same instant" |

## Run

```bash
proofs/check.sh            # all
proofs/check.sh handover   # one
```

`ok` on a design means the promise holds for the sizes in its `.cfg` file. `ok` on a broken variant means the checker still catches it. An `accepted-*` variant must fail too: it shows a limit that the design accepts. `OPEN` is a known gap in the design. Read a failure with `/pstack:statechart`.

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

| Model | Code | Last compared |
|---|---|---|
| `state-tree` | `Tree` in `core/src/ai/run.rs`, and `score` in `core/src/ai/tree.rs`. `core/tests/ai/choices.rs` plays the same tree, `oracle.rs` and `settles.rs` play random ones | `038d415` |
| `ai-save` | `step`, `save` and `restore` in `core/src/ai/run.rs` and `core/src/ai/script.rs`. `core/tests/ai/exhaustive.rs` and `random_trees.rs` play the same story. The store and the zone server do not exist yet, so nothing there checks the age of a save, the short memory or other entities | `038d415` |
| `memory` | `learn`, `forget_faded` and `all` in `core/src/ai/memory.rs` | `e8f2536` |

No code implements the handover, the hits or the map switch yet. When it does, add here the files and functions each model describes, and the commit at which you last compared them. If a listed file changed after that commit, compare again before you trust a pass.
