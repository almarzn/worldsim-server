---
name: zone-protocols
description: Check the protocols between servers with their TLA+ models. Use before and after any change to handovers, ghosts, epochs, acknowledgments, snapshots, crash recovery, leases, the zone map switch, the coordinator, gateways, player connections, the order of input and states, intentions or their outcomes, in the code or in docs/architecture.md.
---

# Zone protocols

Some designs can lose, duplicate or separate entities, cut a player off, or repeat what they do, in ways a test rarely reaches. Each has a model in `proofs/`.

| Model | Promise | Design it follows |
|---|---|---|
| `proofs/handover/Handover.tla` | Never duplicated, never lost, never stuck, crashes included | "Crossing a border" and "When a zone server dies" in `docs/architecture.md` |
| `proofs/lease/Lease.tla` | Two servers never run one zone | "When a zone server dies" |
| `proofs/group/Group.tla` | Two servers never simulate members of one group, and nobody is duplicated, lost or stuck, a crash included | "Groups stay together" |
| `proofs/hit/Hit.tla` | A shot never counts twice, the zone of the target deals with it unless a crash takes it back or the target is gone, and it is not sent for ever | "Crossing a border", "Shots" |
| `proofs/ai-save/AiSave.tla` | No task starts or ends twice, none is skipped, and the AI goes on as if the character had only paused since its save | "How the AI talks to a universe" and "When a zone server dies" |
| `proofs/state-tree/StateTree.tla` | A transition is followed, its sequence goes to its end, then the AI chooses again. A state that runs does not start over, a result counts, a better state wins, the character never idles beside an open state, and it settles | "A sequence goes to its end", "Once a sequence is over", "The end of a group waits" and "One step makes one change" |
| `proofs/reaction/Reaction.tla` | A sequence goes to its end, conditions come in the order they are written, each one leads once, a state that failed is left aside for a while | "A sequence goes to its end", "One step makes one change", "A condition leads once", "A condition stops after one second" and "A state that fails is left aside" |
| `proofs/memory/Memory.tla` | Order and repeats change nothing, a rumor never replaces something surer | "Memory is short" |
| `proofs/layout-switch/LayoutSwitch.tla` | Two zones never use different maps, nobody waits forever | "Switching maps at the same instant" |
| `proofs/gateway/Gateway.tla` | Input counts once and in order, the screen never goes back, the player gets control back | "Gateways" |
| `proofs/connection/Connection.tla` | Only another device puts a player out | "Gateways" |
| `proofs/driving/Driving.tla` | A motion from before a correction never undoes it, and the client and the zone end up with the ride at one place | "Driving" |
| `proofs/crash/Crash.tla` | One contact never pushes a ride twice, no ride is pushed alone, every contact ends | "Crashes" |
| `proofs/pile-up/PileUp.tla` | The same when several rides run into one, and no push undoes another | "Crashes" |
| `proofs/lane/Lane.tla` | Two rides of the traffic are never at the same place on a lane that two zones share, and each gets to its end | "The traffic of several zones" |
| `proofs/lane-switch/LaneSwitch.tla` | The same while the halves of the lane change zone with the map, unless a server dies within seconds of it | "When the map changes" |
| `proofs/ride/Ride.tla` | A ride is never there twice, never lost, and it is where its driver is | "Crossing a border", "A ride crosses with its driver" |
| `proofs/intention/Intention.tla` | One outcome for each intention, carried out at most once, and no zone says something false | "Bus" and "Intentions" |
| `proofs/stream-memory/StreamMemory.tla` | A module without a database knows its intentions again before it sends another, and silence is real | "Police" |
| `proofs/case-level/CaseLevel.tla` | How bad a case is outlives the module that decided it | "Police" |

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
| `state-tree` | `Tree` in `core/src/ai/run.rs`, and `score` in `core/src/ai/tree.rs`. `core/tests/ai/choices.rs` plays the same tree, `oracle.rs` and `settles.rs` play random ones. `core/src/ai/traps.rs` refuses the trees that break its promises | `de44fab` |
| `hit` | `hits.rs`, and `is_hit`, `found` and `send_hits` in `border.rs`, both in `zone-server/src`. `zone-server/tests/across.rs` plays it on a bad bus, with a target that changes zone and servers that die. A target frozen or on its way in is not tested on purpose. For passers-by, `taken` in `passers.rs`, played by `zone-server/tests/passers.rs`: there, each part of the design that is removed fails a test | the commit that adds `hits.rs` |
| `crash` | All of `contacts.rs`, `collide_across` and `take_pushes_in` in `simulation.rs`, `push` in `rides.rs`, `found_ride` and `send_blows` in `border.rs`, all in `zone-server/src`. How a push finds the zone of its ride is `Sending` in `hits.rs`. The code also forgets a push after 1 s, which the model does not know. What a third ride does is in `pile-up`. `zone-server/tests/riding/crashes.rs` plays it on a bad bus, with rides that change zone and servers that die | the commit that adds `contacts.rs` |
| `pile-up` | `guesses`, `can_decide` and `come` in `zone-server/src/contacts.rs`, `knocked` and `push` in `rides.rs`. `several_rides_pile_up_across_the_line_as_in_one_zone` compares it with one zone | the commit that adds `proofs/pile-up` |
| `lane` | `zone-server/src/shared_lanes.rs`, `receive`, `hear` and `show_lanes` in `passers.rs`, `build`, `closed`, `let_go` and `take_in` in `traffic/following.rs`. `zone-server/tests/lanes.rs` plays it with losses, stretches of late messages and servers that die. Each part of the design that is removed fails a test there or in `shared_lanes.rs`. That a ride which comes at full speed can still brake is not in the model | the commit that adds `shared_lanes.rs` |
| `lane-switch` | `redraw`, `hear`, `see`, `go_by`, `is_settled` and `before` in `zone-server/src/shared_lanes.rs`, `leave_lanes` and `later` in `passers.rs`, `redraw`, `unsettled`, `settle` and `let_go` in `traffic/following.rs`, and `traffic/cuts.rs`. `zone-server/tests/lanes.rs` plays it with four zones, losses and servers that die. The model has one lane and no crossing roads: that turns stay granted to one ride at a time, and that those behind a ride that comes give theirs back (`goes_first`), is only in the tests | the commit that adds `proofs/lane-switch` |
| `ride` | All of `keeper.rs`, `leave`, `come`, `stand`, `part` and `go_home` in `rides.rs`, `receive`, `take_player` and `stands_alone` in `border.rs`, all in `zone-server/src`. `zone-server/tests/riding.rs` plays it on a bad bus, with two drivers and servers that die | the commit that adds `keeper.rs` |
| `reaction` | `Tree::next`, `lead`, `end`, `follow_to`, `lead_to`, `set_aside`, `forget_stopped` and `start` in `core/src/ai/run.rs`. `core/tests/ai/reaction.rs` plays its stories, `oracle.rs` plays it on random trees | `de44fab` |
| `ai-save` | `step`, `save` and `restore` in `core/src/ai/run.rs` and `core/src/ai/script.rs`. `core/tests/ai/exhaustive.rs` and `random_trees.rs` play the same story. `core/src/record.rs` turns a save into plain fields. `save` and `resume` of both universes add the short memory, and `universes/*/rules/tests/saved.rs` compares a character that moves with one that stays. The zone server does not use them yet, so nothing checks the age of a save or other entities | `de44fab` |
| `memory` | `learn`, `forget_faded` and `all` in `core/src/ai/memory.rs` | `4055742` |
| `intention`, the module side | `world-messages/src/open_intentions.rs` | `92b3732` |
| `intention`, the zone side | `Intention::duty_at` and `Intention::end_forgotten_at` in `world-messages/src/message.rs`, run by `bus/tests/intentions.rs` | `92b3732` |
| `handover`, for players on foot: no marker, because no player is ever removed. A group is one player | `Border` in `zone-server/src/border.rs`, `take`, `save` and `load` in `snapshots/src/lib.rs`, run by `snapshots/src/nats.rs` and `memory.rs`. `zone-server/tests/crossing.rs` plays it with losses, crashes and cut-offs | `994147a` |
| `lease` | `Lease` in `snapshots/src/lease.rs`, `Hold` in `snapshots/src/nats.rs` and `memory.rs`, and `Held` and `Post` in `zone-server/src/post.rs`. The coordinator that leads has a lease too | the commit that adds `post.rs` |
| `layout-switch` | `snapshots/src/drawn.rs`, `hold`, `drawn` and `draw` in `snapshots/src/nats.rs`, `zone-server/src/atlas.rs`, and `Post::turn` in `zone-server/src/post.rs`. `zone-server/tests/crossing.rs` plays it with servers that die and are cut off. Nothing checks that the maps are good ones: `coordinator/tests/balance.rs` does | the commit that adds `post.rs` |
| `gateway`, the gateway side. In place of `Look`, a gateway hears every zone, and sends the input of a player that no zone shows to all of them | `gateway/src/lib.rs`, `gateway/src/round.rs` | `994147a` |
| `gateway`, the client: `See`, `Reconnect` and `SendAgain` | `network/src/client.rs` | `9024727` |
| `gateway`, the zone side. Without a `--layout`, there is no store, so a new server does not know the last connection: the code is `broken-old-connection` then. An answered shot is not always fired: the zone drops one that is too late, one too many, or one from a player who cannot fire. `ShotsHappen` does not cover that | `zone-server/src/simulation.rs`, `zone-server/src/player.rs`, `zone-server/src/traveller.rs`, `zone-server/src/border.rs` | `994147a` |
| `connection` | `from_zone`, `from_player`, `take_over`, `raise` and `forget` in `gateway/src/lib.rs`, `hear` and `controller` in `gateway/src/round.rs`, `step` and `remove_silent` in `zone-server/src/simulation.rs` | `667397e` |
| `handover`, for passers-by: the store hears of one when it first arrives somewhere, and a new server marks as removed those that it loads | `zone-server/src/passers.rs`, played by `zone-server/tests/passers.rs` with losses, late copies and crashes | the commit that adds `passers.rs` |
| `intention`, the zone side, without saving: a new server has new characters. What a character was asked goes with it (`CarryAll`), and so does the tick at which it stops (`StopFirst`). In the model no character goes down or makes way: here one that is down or gone is silent, which counts as expired | `leave` and `come` in `zone-server/src/link.rs`, and `zone-server/src/errands.rs`. Played by `zone-server/tests/link.rs`, and by `zone-server/tests/errands.rs` with two zones, losses and crashes | the commit that adds `errands.rs` |
| `stream-memory` | `Police::run`, `hear`, `record`, `hear_outcome` and `forget` in `universes/urban/modules/police/src/lib.rs` | `ba53c77` |
| `case-level` | `Police::note` in `universes/urban/modules/police/src/lib.rs`, `Case::needs_note` and `Case::add` in `cases.rs`. `a_long_case_is_as_bad_after_restarts` plays it | `33b0993` |
| `driving`, without the slide after a crash, in which the zone moves the ride and keeps `placed` | `Rides::drive` and `Rides::knock` in `zone-server/src/rides.rs`, `View::driving`, `Client::show` and `Client::speak` in `network/src/client.rs`, `obey` in `simulator/src/play/page/app.js` | `8830fcc` |
| `intention`, what the bus does | `publish`, `catch_up` and `Reader::Since` in `bus/src/nats.rs` and `bus/src/memory.rs` | `92b3732` |

No other code implements these protocols yet. When it does, add here the files and functions each model describes, and the commit at which you last compared them. If a listed file changed after that commit, compare again before you trust a pass.
