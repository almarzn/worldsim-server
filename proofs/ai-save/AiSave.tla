------------------------------- MODULE AiSave -------------------------------
(* One character goes on with its life while it is saved, handed to         *)
(* another zone server, or loaded again after a crash. Its AI is a group of *)
(* two states, "a" and "b", chosen by score. When the task of "a" is done,  *)
(* a transition leads to "b".                                               *)
(*                                                                         *)
(* A twin lives through the same inputs without ever leaving its server.    *)
(* The character must always be where its twin is, and what a task does     *)
(* when it starts or ends must have happened exactly once.                  *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe" and       *)
(* "When a zone server dies". The switches are all TRUE in the design.      *)
(*                                                                         *)
(* Taken for granted, because proofs/handover shows it: one server at a     *)
(* time simulates the character, and the store refuses a former owner.      *)
(*                                                                         *)
(* A crash takes the character and what it did to the world back to the     *)
(* same save, so "once" is about the life that the store kept. What left    *)
(* the zone before the crash, such as an event on the bus, is not modeled.  *)
EXTENDS Naturals

CONSTANTS
    MaxTicks, MaxSaves, MaxMoves, MaxCrashes,
    ResumeTasks,     \* a new server resumes the active task instead of starting it again
    SaveTogether,    \* a save holds the AI and the world of the same tick
    SaveResult,      \* a save holds the result that the AI has not acted on yet
    SaveHold,        \* a save says whether a transition chose the active state
    SaveMemory,      \* a save holds the short memory
    RefuseOlder,     \* the store refuses a save older than the one it holds
    HoldTransitions  \* scores leave a state alone when a transition chose it

VARIABLES
    clock,           \* the tick, which never goes back
    ai,              \* where the character is in its AI, and what it remembers
    lastAi,          \* the same, one tick earlier
    world,           \* world.starts[n], world.ends[n]: how often the n-th task started and ended
    entered,         \* this server has told the universe about the active task
    twin,            \* [ai, world] of the twin
    epoch,           \* grows each time another server takes over
    store,           \* the record that the store holds
    net,             \* saves in flight. They stay, so they can arrive late or twice
    newest,          \* the latest tick of a save that the store has accepted
    undone,          \* scores took the character out of a state that a transition had chosen
    saves, moves, crashes

vars == <<clock, ai, lastAi, world, entered, twin, epoch, store, net, newest, undone,
          saves, moves, crashes>>

States == {"a", "b"}
Tasks  == 1..(MaxTicks + 1)      \* at most one change per tick
Counts == [Tasks -> 0..3]
Ais    == [at : States, n : Tasks, done : BOOLEAN, held : BOOLEAN, knows : 0..MaxTicks]
Worlds == [starts : Counts, ends : Counts]
Twins  == [ai : Ais, world : Worlds]
Saves  == [epoch : 0..(MaxMoves + MaxCrashes), tick : 0..MaxTicks,
           ai : Ais, world : Worlds, twin : Twins]

TypeOK ==
    /\ clock \in 0..MaxTicks
    /\ ai \in Ais /\ lastAi \in Ais /\ world \in Worlds
    /\ entered \in BOOLEAN /\ undone \in BOOLEAN
    /\ twin \in Twins
    /\ epoch \in 0..(MaxMoves + MaxCrashes)
    /\ store \in Saves
    /\ \A m \in net : m \in Saves
    /\ newest \in 0..MaxTicks

None       == [n \in Tasks |-> 0]
Add(f, n)  == [f EXCEPT ![n] = @ + 1]

FirstAi    == [at |-> "a", n |-> 1, done |-> FALSE, held |-> FALSE, knows |-> 0]
FirstWorld == [starts |-> Add(None, 1), ends |-> None]

-----------------------------------------------------------------------------
\* What a save keeps

Record(tick) ==
    LET from == IF SaveTogether THEN ai ELSE lastAi IN
    [epoch |-> epoch, tick |-> tick,
     ai    |-> [from EXCEPT !.done  = @ /\ SaveResult,
                            !.held  = @ /\ SaveHold,
                            !.knows = IF SaveMemory THEN @ ELSE 0],
     world |-> world,
     twin  |-> twin]

Init ==
    /\ clock = 0
    /\ ai = FirstAi /\ lastAi = FirstAi /\ world = FirstWorld
    /\ entered = TRUE /\ undone = FALSE
    /\ twin = [ai |-> FirstAi, world |-> FirstWorld]
    /\ epoch = 0
    /\ store = [epoch |-> 0, tick |-> 0, ai |-> FirstAi, world |-> FirstWorld, twin |-> twin]
    /\ net = {} /\ newest = 0
    /\ saves = 0 /\ moves = 0 /\ crashes = 0

-----------------------------------------------------------------------------
\* One tick of the AI

\* `best` is the state with the best score, `done` what the task answers, and
\* `sees` whether the character learns something.
Changes(x, best) == x.done \/ (best # x.at /\ ~(x.held /\ HoldTransitions))

NextAi(x, best, done, sees) ==
    LET byTransition == x.done /\ x.at = "a" IN
    [at    |-> IF byTransition THEN "b" ELSE IF Changes(x, best) THEN best ELSE x.at,
     n     |-> IF Changes(x, best) THEN x.n + 1 ELSE x.n,
     done  |-> done,
     held  |-> IF Changes(x, best) THEN byTransition ELSE x.held,
     knows |-> IF sees THEN clock + 1 ELSE x.knows]

NextWorld(w, x, best) ==
    IF Changes(x, best)
    THEN [starts |-> Add(w.starts, x.n + 1), ends |-> Add(w.ends, x.n)]
    ELSE w

Tick(best, done, sees) ==
    /\ clock < MaxTicks
    /\ ai.n <= MaxTicks /\ twin.ai.n <= MaxTicks
    /\ clock' = clock + 1
    /\ lastAi' = ai
    /\ ai' = NextAi(ai, best, done, sees)
    /\ LET w == IF entered \/ ResumeTasks THEN world
                ELSE [world EXCEPT !.starts = Add(@, ai.n)]
       IN world' = NextWorld(w, ai, best)
    /\ entered' = TRUE
    /\ twin' = [ai    |-> NextAi(twin.ai, best, done, sees),
                world |-> NextWorld(twin.world, twin.ai, best)]
    /\ undone' = (undone \/ (ai.held /\ ~ai.done /\ Changes(ai, best)))
    /\ UNCHANGED <<epoch, store, net, newest, saves, moves, crashes>>

-----------------------------------------------------------------------------
\* Saves, handovers and crashes, always between two ticks

Save ==
    /\ saves < MaxSaves
    /\ net' = net \cup {Record(clock)}
    /\ saves' = saves + 1
    /\ UNCHANGED <<clock, ai, lastAi, world, entered, twin, epoch, store, newest, undone,
                   moves, crashes>>

StoreSave(m) ==
    /\ m.epoch = store.epoch
    /\ m.tick >= store.tick \/ ~RefuseOlder
    /\ store' = m
    /\ newest' = IF m.tick > newest THEN m.tick ELSE newest
    /\ UNCHANGED <<clock, ai, lastAi, world, entered, twin, epoch, net, undone,
                   saves, moves, crashes>>

\* The new server saves what it receives, then goes on from there.
Move ==
    /\ moves < MaxMoves
    /\ LET r == [Record(clock) EXCEPT !.epoch = epoch + 1] IN
        /\ store' = r
        /\ ai' = r.ai /\ lastAi' = r.ai /\ world' = r.world
    /\ newest' = clock
    /\ epoch' = epoch + 1
    /\ entered' = FALSE
    /\ moves' = moves + 1
    /\ UNCHANGED <<clock, twin, net, undone, saves, crashes>>

\* The server dies, and another one loads the record.
Crash ==
    /\ crashes < MaxCrashes
    /\ store' = [store EXCEPT !.epoch = epoch + 1]
    /\ ai' = store.ai /\ lastAi' = store.ai /\ world' = store.world
    /\ twin' = store.twin
    /\ epoch' = epoch + 1
    /\ entered' = FALSE
    /\ crashes' = crashes + 1
    /\ UNCHANGED <<clock, net, newest, undone, saves, moves>>

Next ==
    \/ \E best \in States, done, sees \in BOOLEAN : Tick(best, done, sees)
    \/ Save \/ Move \/ Crash
    \/ \E m \in net : StoreSave(m)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* Never twice: nothing that a task does at its start or its end is repeated.
NeverTwice == \A n \in Tasks : world.starts[n] <= 1 /\ world.ends[n] <= 1

\* Never skipped: every task so far has started, and all but the active one have ended.
NeverSkipped == \A n \in Tasks :
    /\ n <= ai.n => world.starts[n] >= 1
    /\ n < ai.n => world.ends[n] >= 1

\* Same life: the character is where it would be without any move or crash
\* since its save, with the same results, choices and memory.
SameLife == ai = twin.ai

\* The store never goes back to an older save.
KeepsNewest == store.tick = newest

\* A state chosen by a transition stays until it finishes.
TransitionKept == ~undone
=============================================================================
