------------------------------- MODULE AiSave -------------------------------
(* One character goes on with its life while it is saved, handed to         *)
(* another zone server, or loaded again after a crash. Its AI is a group of *)
(* two states, "a" and "b", chosen by score. When the task of "a" is done,  *)
(* a transition leads to "b".                                               *)
(*                                                                         *)
(* A twin lives through the same inputs without ever leaving its server.    *)
(* The twin is told right, whatever the switches say: the promises compare  *)
(* the character with it.                                                   *)
(* The character must always be where its twin is, and what a task does     *)
(* when it starts or ends must have happened exactly once.                  *)
(* A move takes time. The character is frozen meanwhile and sees nothing,   *)
(* so its twin pauses for as long.                                          *)
(*                                                                         *)
(* The next server can run another version of the AI, where the active      *)
(* state has other tasks. The character then starts again from the top, and *)
(* so does its twin.                                                        *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe" and       *)
(* "When a zone server dies". The switches are all TRUE in the design.      *)
(*                                                                         *)
(* Taken for granted, because proofs/handover shows it: one server at a     *)
(* time simulates the character, and the store refuses a former owner.      *)
(*                                                                         *)
(* A crash takes the character and what its tasks did to it back to the     *)
(* same save, so "once" is about the life that the store kept. Another      *)
(* entity that a task touched, such as the target of a shot, has a record   *)
(* of its own, saved at another tick. After a crash, what it received can   *)
(* count twice or be lost: that is accepted, and accepted-other-entity.cfg  *)
(* shows it.                                                                *)
EXTENDS Naturals

CONSTANTS
    MaxTicks, MaxSaves, MaxMoves, MaxCrashes,
    MaxOtherSaves,   \* saves of another entity. They only matter after a crash
    MaxChanges,      \* how many times the next server runs another version of the AI
    ResumeTasks,     \* a new server resumes the active task instead of starting it again
    SaveTogether,    \* a save holds the AI and the world of the same tick
    SaveResult,      \* a save holds the result that the AI has not acted on yet
    SaveHold,        \* a save says whether a transition chose the active state
    SaveMemory,      \* a save holds the short memory
    CheckTasks,      \* a server compares the tasks of the active states with the save
    ForgetTasks,     \* a character that starts again from the top drops its old tasks first
    RefuseOlder,     \* the store refuses a save older than the one it holds
    RecordHold,      \* the AI notes that a transition chose the active state
    HoldTransitions  \* scores leave a state alone when a transition chose it

VARIABLES
    clock,           \* the tick, which never goes back
    ai,              \* where the character is in its AI, and what it remembers
    lastAi,          \* the same, one tick earlier. Only followed when a save can use it
    world,           \* world.starts[n], world.ends[n]: how often the n-th task started and ended
    other,           \* other.now[n]: how often another entity received the start of the n-th
                     \* task. other.saved: the same, in the record of that entity
    moving,          \* the character is frozen, on its way to another server
    entered,         \* this server has told the universe about the active task
    twin,            \* [ai, world] of the twin
    epoch,           \* grows each time another server takes over
    store,           \* the record that the store holds
    net,             \* saves in flight. They stay, so they can arrive late or twice
    newest,          \* the latest tick of a save that the store has accepted
    undone,          \* scores took the character out of a state that a transition had chosen
    saves, moves, crashes, changes, otherSaves

vars == <<clock, ai, lastAi, world, other, moving, entered, twin, epoch, store, net, newest,
          undone, saves, moves, crashes, changes, otherSaves>>

States == {"a", "b"}             \* "top": it starts again, and has not chosen yet
Tasks  == 1..(MaxTicks + MaxChanges + 1)      \* at most one change per tick
Counts == [Tasks -> 0..3]
Ais    == [at : States \cup {"top"}, n : Tasks, done : BOOLEAN, held : BOOLEAN, knows : 0..MaxTicks]
Worlds == [starts : Counts, ends : Counts]
Twins  == [ai : Ais, world : Worlds]
Saves  == [epoch : 0..(MaxMoves + MaxCrashes), tick : 0..MaxTicks,
           ai : Ais, world : Worlds, twin : Twins]

TypeOK ==
    /\ clock \in 0..MaxTicks
    /\ ai \in Ais /\ lastAi \in Ais /\ world \in Worlds
    /\ other \in [now : Counts, saved : Counts]
    /\ moving \in BOOLEAN /\ entered \in BOOLEAN /\ undone \in BOOLEAN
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
    /\ other = [now |-> FirstWorld.starts, saved |-> FirstWorld.starts]
    /\ moving = FALSE /\ entered = TRUE /\ undone = FALSE
    /\ twin = [ai |-> FirstAi, world |-> FirstWorld]
    /\ epoch = 0
    /\ store = [epoch |-> 0, tick |-> 0, ai |-> FirstAi, world |-> FirstWorld, twin |-> twin]
    /\ net = {} /\ newest = 0
    /\ saves = 0 /\ moves = 0 /\ crashes = 0 /\ changes = 0
    /\ otherSaves = 0

-----------------------------------------------------------------------------
\* One tick of the AI

\* `best` is the state with the best score, `done` what the task answers, and
\* `sees` whether the character learns something.
Changes(x, best, holds) == x.at = "top" \/ x.done \/ (best # x.at /\ ~(x.held /\ holds))

NextAi(x, best, done, sees, holds, records) ==
    LET byTransition == x.done /\ x.at = "a" IN
    [at    |-> IF byTransition THEN "b" ELSE IF Changes(x, best, holds) THEN best ELSE x.at,
     n     |-> IF Changes(x, best, holds) THEN x.n + 1 ELSE x.n,
     done  |-> done,
     held  |-> IF Changes(x, best, holds) THEN byTransition /\ records ELSE x.held,
     knows |-> IF sees THEN clock + 1 ELSE x.knows]

\* What an old task left behind ends when the universe is told to forget it.
NextWorld(w, x, best, holds, forgets) ==
    IF Changes(x, best, holds)
    THEN [starts |-> Add(w.starts, x.n + 1),
          ends   |-> IF x.at = "top" /\ ~forgets THEN w.ends ELSE Add(w.ends, x.n)]
    ELSE w

Tick(best, done, sees) ==
    /\ clock < MaxTicks /\ ~moving
    /\ ai.n + 1 \in Tasks /\ twin.ai.n + 1 \in Tasks
    /\ clock' = clock + 1
    /\ lastAi' = IF SaveTogether THEN FirstAi ELSE ai
    /\ ai' = NextAi(ai, best, done, sees, HoldTransitions, RecordHold)
    /\ LET w == IF entered \/ ResumeTasks \/ ai.at = "top" THEN world
                ELSE [world EXCEPT !.starts = Add(@, ai.n)]
       IN world' = NextWorld(w, ai, best, HoldTransitions, ForgetTasks)
    /\ other' = [other EXCEPT !.now = [n \in Tasks |->
                    @[n] + world'.starts[n] - world.starts[n]]]
    /\ entered' = TRUE
    /\ twin' = [ai    |-> NextAi(twin.ai, best, done, sees, TRUE, TRUE),
                world |-> NextWorld(twin.world, twin.ai, best, TRUE, TRUE)]
    /\ undone' = (undone \/ (/\ twin.ai.held /\ ~twin.ai.done
                             /\ Changes(ai, best, HoldTransitions)))
    /\ UNCHANGED <<moving, epoch, store, net, newest, saves, moves, crashes, changes, otherSaves>>

Restart(x) == [x EXCEPT !.at = "top", !.done = FALSE, !.held = FALSE]

-----------------------------------------------------------------------------
\* Saves, handovers and crashes, always between two ticks

Save ==
    /\ saves < MaxSaves /\ ~moving
    /\ net' = net \cup {Record(clock)}
    /\ saves' = saves + 1
    /\ UNCHANGED <<clock, ai, lastAi, world, other, moving, entered, twin, epoch, store, newest,
                   undone, moves, crashes, changes, otherSaves>>

\* The other entity is saved at a tick of its own.
SaveOther ==
    /\ otherSaves < MaxOtherSaves
    /\ other' = [other EXCEPT !.saved = other.now]
    /\ otherSaves' = otherSaves + 1
    /\ UNCHANGED <<clock, ai, lastAi, world, moving, entered, twin, epoch, store, net, newest,
                   undone, saves, moves, crashes, changes>>

StoreSave(m) ==
    /\ m.epoch = store.epoch
    /\ m.tick >= store.tick \/ ~RefuseOlder
    /\ store' = m
    /\ newest' = IF m.tick > newest THEN m.tick ELSE newest
    /\ UNCHANGED <<clock, ai, lastAi, world, other, moving, entered, twin, epoch, net, undone,
                   saves, moves, crashes, changes, otherSaves>>

\* What a server makes of a saved AI. When the tasks of its active states changed, it starts
\* again from the top. A server that does not compare them takes another task for the one
\* that was running.
Load(saved, changed) ==
    IF ~changed THEN saved
    ELSE IF CheckTasks THEN Restart(saved)
    ELSE [saved EXCEPT !.n = @ + 1]

\* The character is frozen when it leaves, and until the next server has it.
Leave ==
    /\ moves < MaxMoves /\ ~moving
    /\ moving' = TRUE
    /\ moves' = moves + 1
    /\ UNCHANGED <<clock, ai, lastAi, world, other, entered, twin, epoch, store, net, newest,
                   undone, saves, crashes, changes, otherSaves>>

\* What happens around it meanwhile is lost on it, and on its twin.
MissTick ==
    /\ moving /\ clock < MaxTicks
    /\ clock' = clock + 1
    /\ UNCHANGED <<ai, lastAi, world, other, moving, entered, twin, epoch, store, net, newest,
                   undone, saves, moves, crashes, changes, otherSaves>>

\* The new server saves what it receives, then goes on from there.
Arrive(changed) ==
    /\ moving
    /\ changed => changes < MaxChanges /\ ai.n + 1 \in Tasks
    /\ LET r == [Record(clock) EXCEPT !.epoch = epoch + 1, !.ai = Load(@, changed),
                                      !.twin.ai = IF changed THEN Restart(@) ELSE @] IN
        /\ store' = r
        /\ ai' = r.ai /\ lastAi' = r.ai /\ world' = r.world /\ twin' = r.twin
    /\ newest' = clock
    /\ epoch' = epoch + 1
    /\ entered' = FALSE /\ moving' = FALSE
    /\ changes' = IF changed THEN changes + 1 ELSE changes
    /\ UNCHANGED <<clock, other, net, undone, saves, moves, crashes, otherSaves>>

\* The server dies, and another one loads the records, each from its own tick.
Crash(changed) ==
    /\ crashes < MaxCrashes
    /\ changed => changes < MaxChanges /\ store.ai.n + 1 \in Tasks
    /\ LET r == [store EXCEPT !.epoch = epoch + 1, !.ai = Load(@, changed),
                              !.twin.ai = IF changed THEN Restart(@) ELSE @] IN
        /\ store' = r
        /\ ai' = r.ai /\ lastAi' = r.ai /\ world' = r.world /\ twin' = r.twin
    /\ other' = [other EXCEPT !.now = other.saved]
    /\ epoch' = epoch + 1
    /\ entered' = FALSE /\ moving' = FALSE
    /\ crashes' = crashes + 1
    /\ changes' = IF changed THEN changes + 1 ELSE changes
    /\ UNCHANGED <<clock, net, newest, undone, saves, moves, otherSaves>>

Next ==
    \/ \E best \in States, done, sees \in BOOLEAN : Tick(best, done, sees)
    \/ Save \/ SaveOther \/ Leave \/ MissTick
    \/ \E changed \in BOOLEAN : Arrive(changed) \/ Crash(changed)
    \/ \E m \in net : StoreSave(m)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* Never twice: nothing that a task does at its start or its end is repeated.
NeverTwice == \A n \in Tasks : world.starts[n] <= 1 /\ world.ends[n] <= 1

\* Never skipped: every task so far has started, and all but the active one have ended.
NeverSkipped == \A n \in Tasks :
    /\ n <= ai.n => world.starts[n] >= 1
    /\ n < ai.n => world.ends[n] >= 1

\* Same life: the character is where its twin is, who never moved nor crashed
\* since the save, with the same results, choices and memory. When a server runs an AI with
\* other tasks, both start again from the top.
SameLife == ai = twin.ai

\* Another entity receives each start exactly as often as from the twin: once. How a message
\* gets there when the network loses or repeats it is in proofs/hit.
OthersOnce == other.now = twin.world.starts

\* What the design promises about it: that holds until a server dies.
OthersOnceUntilCrash == crashes = 0 => OthersOnce

\* The store never goes back to an older save.
KeepsNewest == store.tick = newest

\* A state chosen by a transition stays until it finishes.
TransitionKept == ~undone
=============================================================================
