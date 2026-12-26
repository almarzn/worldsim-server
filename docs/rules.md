# Rules

These rules are fixed. They protect the five critical requirements of the [architecture](architecture.md): distributed, modular, fast, highly available, recoverable. An agent never works around one, never softens one, and never edits this file. When a rule blocks the work, stop, say which rule and why, and wait for an answer.

Each rule has a check. While the check does not exist yet, building it is part of the first task that touches the rule.

## Core and universes

1. **The core only knows entities, zones, paths, events and intentions.** Anything with a real-world name, such as a weapon, a car or the police, belongs to a universe.
   Check: a test reads the crate dependencies. No core crate depends on a universe.
2. **A second universe plugs in without changing the core.**
   Check: the tiny medieval universe, with horses and bows, builds and runs its tests.
3. **The AI chooses from numbers and tags.** It never branches on an ability's name.
   Check: the same AI code runs both universes. `AbilityId` cannot be compared to a literal.
4. **Every part of the core sits behind a trait, with at least two tested implementations.**
   Check: tests run with a single zone and with a grid, and with the bus in memory and with NATS.

## Zones

5. **Nothing outside the zone code knows how the world is split.** The rest asks `ZoneLayout` who owns a position.
   Check: the whole test suite also passes with a single zone.
6. **A zone number never leaves the simulation.** A gameplay event carries a position.
   Check: no zone field in the `world` messages.
7. **An entity has one owner at any time.** A handover is acknowledged and carries an epoch number.
   Check: `proofs/check.sh`, and an assertion at every tick of the replay bench.
8. **Adding a server adds capacity.** No part is built to run as a single copy that everything depends on.
   Check: the growth scenario of the load bench, with twice the zone servers.

## Time and messages

9. **Whatever reacts in milliseconds stays in the zone server:** positions, sight, shots. It never waits for a slow module.
   Check: the tick code has no bus call that waits for a reply.
10. **A slow module listens to events, and produces intentions and events of its own.** It neither reads nor writes positions or shots.
    Check: slow modules only depend on the crate that defines events and intentions.
11. **A message that must not be lost is acknowledged or kept by JetStream.** Receiving it twice changes nothing.
    Check: the replay bench loses, repeats and reorders messages.
12. **The server decides every result.** Clients choose how to show it. A player's vehicle is optimistic: its client's movement counts at once, and the server checks it afterwards and corrects what breaks the limits.
    Check: bots with early, late and missing animations all end in the server's state.
13. **The game mapping is data loaded at start-up.** No packet goes through it.
    Check: the gateway crate does not depend on the mapping.
14. **An intention is short.** Its type sets its lifetime, it has an ID, and it gets one outcome: done, failed or expired. Long memory stays in the module.
    Check: a type without a lifetime is refused. On the replay bench, no intention is still open after its deadline.
15. **Modules never call each other and never read each other's data.** They publish versioned events, which can gain a field but never lose or change one.
    Check: no module crate depends on another. CI compares the event schemas with the last release.
16. **The server ranks the modules. A module never does.** It only sorts its own intentions.
    Check: an intention has no field for a priority against other modules. On the replay bench, two modules that want the same character follow the configured order.

## State and failures

17. **Any program can die at any time without stopping the game.** What only it knew is a few seconds old at most, or a passer-by that can be replaced. A gateway or a coordinator knows nothing that another one cannot find again.
    Check: the failure scenarios of both benches, which kill each program in turn.
18. **A zone saves an entity it receives before it simulates it, and loads one with a new epoch.** The store refuses a save from a former owner. A server that cannot reach the store stops by itself.
    Check: `proofs/check.sh`, and the crash scenarios of the replay bench.
19. **What a player earned never goes back.** Money and items change in one database transaction, made by the slow module in charge.
    Check: a zone killed in the middle of a sale ends with the money and the item on the same side.
20. **The tick never waits for the snapshot store or the database.**
    Check: the tick code depends on neither client. With a slow store, tick time stays the same on the load bench.

## Proof

21. **A protocol between servers is modeled before it is coded.**
    Check: its model is in `proofs/`, the design passes and every broken variant fails.
22. **Never weaken a model, a proof or a test to make it pass.** A failure is a finding. Report it.
    Check: review of every PR that touches `proofs/` or a test.
23. **Same seed, same run, on the replay bench.**
    Check: two runs with the same seed end with the same state hash.
24. **No performance gain without a measurement** before and after, on the same scenario.
    Check: the load bench report is in the PR.

## Origin

25. **No code, file or name from an existing game enters this repository.** Behaviors are designed here.
    Check: review of every PR.
