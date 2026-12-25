------------------------------ MODULE Reaction ------------------------------
(* What can interrupt what, for one character:                             *)
(*                                                                         *)
(*     t1, t2      where two conditions lead, such as "threat -> police".   *)
(*                 The first one is written before the second one.          *)
(*     e           where an event leads, such as "hit -> stagger"          *)
(*     x, y        a sequence: the end of t1, t2 or e can lead to x, the   *)
(*                 end of x to y, and the end of y back to x               *)
(*     best, next  chosen by scores. "best" wins, but it can fail          *)
(*                                                                         *)
(* At each step the conditions become true or false as they like, an event *)
(* comes or not, the active state can close, and its task ends or not.     *)
(*                                                                         *)
(* The design remembers what the character is busy with, and why. It is    *)
(* busy until the whole sequence is done, or until its reason stops.       *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe". The     *)
(* switches are all TRUE in the design.                                    *)
(*                                                                         *)
(* The states are all side by side here. proofs/state-tree has the groups, *)
(* and core/tests/ai/oracle.rs has both on the real code.                  *)
(*                                                                         *)
(* The promises never use what the design notes. They have a memory of     *)
(* their own, `mind`.                                                      *)
EXTENDS Naturals

CONSTANTS
    Pause,           \* how many steps a state that failed is left aside
    Closes,          \* whether states can close
    Linger,          \* how many steps a condition still counts after it stopped holding
    WaitForEnd,      \* a condition that counted already lets the character finish
    WholeSequence,   \* ... the whole sequence, not only the active state
    NoteHidden,      \* ... even if it could not lead when it started
    RisingLeads,     \* a condition that starts leads at once
    WrittenFirst,    \* ... unless the character is busy for one written before
    KeepOrder,       \* ... or one written before waits for the character too
    AfterEvent,      \* ... and one step later if an event came at that very step
    LingerAtAll,     \* a condition that stops for a moment has not stopped
    FreeAfter,       \* once it has stopped, the character is not busy with it any more
    OnlyOnce,        \* a condition has had its turn when its sequence is done
    SpentAnyway,     \* ... even if something else happens at that very step
    ResumeCut,       \* ... but not when something cut that sequence
    ResumeClosed,    \* ... or when a state of it closed
    CountAgain,      \* it counts again once it has stopped
    FailedAsksAgain, \* it still counts after a failure
    RestAfterFailure,\* ... once the state it leads to has been left aside for a while
    FollowFirst,     \* the end of a state leads where it says
    RoundOnce,       \* ... but after an event, a sequence that comes back to its start is over
    AskOthers,       \* after a sequence, the next condition comes before any score
    PauseFailed,     \* a state that failed is left aside for a while
    UnlessAlone,     \* ... unless nothing else is open
    KeepRetried,     \* ... and then it is not aside any more
    SaveBusy,        \* a save holds what the character is busy with
    SaveConditions,  \* ... and what the design noted about the conditions
    SaveFailed       \* ... and which states failed

VARIABLES
    at,              \* the active state
    ended,           \* "no", "done" or "failed": what its task answered at the last step
    left,            \* the design: for each condition, the steps before it is forgotten
    served,          \* the design: the conditions that have had their turn
    why,             \* the design: what the character is busy with, see below
    been,            \* the design: the states of the sequence that is under way
    pause,           \* the design: steps before a state that failed can be chosen again
    mind,            \* the memory of the promises
    broken           \* the promises that a step has broken

vars == <<at, ended, left, served, why, been, pause, mind, broken>>

\* Why the character is where it is: 1 or 2 for a condition, or one of these.
Nothing  == 0        \* scores
Reaction == 3        \* an event, or the end of a state that scores chose

Conditions == {1, 2}
Target(i)  == IF i = 1 THEN "t1" ELSE "t2"
States     == {"t1", "t2", "e", "x", "y", "best", "next", "none"}
Scored     == {"best", "next", "none"}
Failing    == {"t1", "t2", "best"}
Promises   == {"ReactionEnds", "RisingWins", "InOrder", "NeverStuck", "OncePerRise", "EndIsFollowed",
               "NeverForgotten", "NoFlash", "NoRing", "FailedWaits", "BestComesBack", "NeverIdle"}

\* mind.ago[i]: steps since the condition held, up to Linger + 1. mind.served: those whose sequence
\* is done since they started. mind.for: what the active state is for, in the terms of `why`.
\* mind.been: the states of that sequence. mind.since[s]: steps since a state failed, up to Pause + 1.
TypeOK ==
    /\ at \in States /\ ended \in {"no", "done", "failed"}
    /\ left \in [Conditions -> 0..(Linger + 1)] /\ served \subseteq Conditions
    /\ why \in 0..3 /\ been \subseteq States /\ pause \in [Failing -> 0..Pause]
    /\ mind \in [ago : [Conditions -> 0..(Linger + 1)], served : SUBSET Conditions,
                 for : 0..3, been : SUBSET States, since : [Failing -> 0..(Pause + 1)]]
    /\ broken \subseteq Promises

Init ==
    /\ at = "best" /\ ended = "no"
    /\ left = [i \in Conditions |-> 0] /\ served = {} /\ why = Nothing /\ been = {}
    /\ pause = [s \in Failing |-> 0]
    /\ mind = [ago |-> [i \in Conditions |-> Linger + 1], served |-> {}, for |-> Nothing, been |-> {},
               since |-> [s \in Failing |-> Pause + 1]]
    /\ broken = {}

First(set) == IF 1 \in set THEN 1 ELSE IF 2 \in set THEN 2 ELSE 0

-----------------------------------------------------------------------------
\* The design

ByScore(rest, other) ==
    IF rest = 0 THEN "best" ELSE IF other THEN "next" ELSE IF UnlessAlone THEN "best" ELSE "none"

\* `holds`: the conditions that are true. `known`: those that counted already. `was`: those that have
\* had their turn. `busy`: what the character is busy with. `rest`: the pauses. `other`: "next" is
\* open. `after`: where the end of the active state leads, or "nowhere". `shut`: it closes.
Decide(known, was, busy, seen, rest, holds, event, other, after, shut) ==
    LET over     == ended # "no"
        follows  == over /\ after # "nowhere" /\ ~shut /\ FollowFirst
        circle   == follows /\ busy = Reaction /\ after \in seen /\ RoundOnce
        finishes == over /\ ~shut /\ (~follows \/ circle)
        goes_on  == busy # Nothing /\ ~finishes /\ ~shut
        mine     == {busy} \cap Conditions
        \* The conditions that have had their turn, after the end of the active state.
        complete == was \cup (IF \/ finishes /\ OnlyOnce /\ (ended = "done" \/ ~FailedAsksAgain)
                                 \/ shut /\ ~ResumeClosed
                              THEN mine ELSE {})
        \* The same when something else comes first.
        cut      == (IF SpentAnyway THEN complete ELSE was)
                    \cup (IF goes_on /\ ~ResumeCut THEN mine ELSE {})
        asks     == {i \in holds \ complete : /\ rest[Target(i)] = 0 /\ ~(shut /\ at = Target(i))
                                              /\ goes_on => i # busy}
        new(i)   == i \notin known /\ RisingLeads /\ (WrittenFirst /\ busy = 1 => i < busy)
        may(i)   == \/ ~goes_on \/ (new(i) /\ (KeepOrder => \A j \in asks : j >= i)) \/ ~WaitForEnd
                    \/ over /\ ~WholeSequence
        lead     == IF finishes /\ ~AskOthers THEN 0 ELSE First({i \in asks : may(i)})
        score    == ByScore(rest["best"], other)
        go(to, for, through, then) ==
            [to |-> to, starts |-> TRUE, why |-> for, been |-> through, served |-> then]
    IN IF event /\ at # "e" THEN go("e", Reaction, {"e"}, cut)
       ELSE IF lead # 0 THEN go(Target(lead), lead, {}, cut)
       ELSE IF follows /\ ~circle
            THEN IF busy \in Conditions THEN go(after, busy, {}, was)
                 ELSE go(after, Reaction, IF RoundOnce THEN seen \cup {after} ELSE {}, was)
       ELSE IF over \/ shut \/ (busy = Nothing /\ score # at) THEN go(score, Nothing, {}, complete)
       ELSE [to |-> at, starts |-> FALSE, why |-> busy, been |-> seen, served |-> was]

-----------------------------------------------------------------------------
\* The promises, in their own words

\* `new`: what the memory becomes before this step moves the character.
Checks(new, holds, event, other, after, shut, to, starts) ==
    LET over      == ended # "no"
        leads_on  == over /\ after # "nowhere" /\ ~(new.for = Reaction /\ after \in new.been)
        \* The character is in the middle of something.
        busy      == new.for # Nothing /\ ~shut /\ (over => leads_on)
        rested(i) == new.since[Target(i)] > Pause
        \* The conditions that still have something to say.
        asks      == {i \in holds \ new.served : /\ rested(i) /\ ~(shut /\ at = Target(i))
                                                 /\ busy => new.for # i}
        \* Those that have just started, unless the character is busy for one written before, or
        \* such a one waits.
        begins    == {i \in asks : /\ mind.ago[i] > Linger
                                   /\ busy => (new.for = Reaction \/ i < new.for) /\ \A j \in asks : j >= i}
        first     == First(asks)
    IN \* The character finishes what it is busy with, unless something new happens.
       (IF busy /\ starts => event \/ (over /\ to = after) \/ \E i \in begins : to = Target(i)
        THEN {} ELSE {"ReactionEnds"}) \cup
       \* A condition leads at once when it starts.
       (IF begins # {} /\ ~event => to = Target(First(IF busy THEN begins ELSE asks))
        THEN {} ELSE {"RisingWins"}) \cup
       \* A condition never passes one written before it, that has something to say too.
       (IF \A i \in Conditions : starts /\ to = Target(i) => \A j \in asks : j >= i
        THEN {} ELSE {"InOrder"}) \cup
       \* Once its reason has stopped, the character does not stay.
       (IF at \notin Scored /\ new.for = Nothing => starts THEN {} ELSE {"NeverStuck"}) \cup
       \* A condition leads to its state until its sequence is done once.
       (IF \A i \in Conditions : starts /\ to = Target(i) => i \in asks
        THEN {} ELSE {"OncePerRise"}) \cup
       \* The end of a state leads where it says.
       (IF busy /\ over /\ ~event /\ begins = {} => to = after THEN {} ELSE {"EndIsFollowed"}) \cup
       \* When the character is not busy, the first condition that has something to say leads.
       (IF first # 0 /\ ~busy /\ ~event => to = Target(first)
        THEN {} ELSE {"NeverForgotten"}) \cup
       \* Nothing starts without a reason.
       (IF starts => over \/ event \/ shut \/ begins # {} \/ at \in Scored \/ new.for = Nothing
        THEN {} ELSE {"NoFlash"}) \cup
       \* After an event, no sequence goes round and round.
       (IF starts /\ over /\ to = after /\ to \in {"x", "y"} => new.for \in Conditions \/ to \notin new.been
        THEN {} ELSE {"NoRing"}) \cup
       \* A state that failed gives another one its chance.
       (IF starts /\ to = "best" /\ other => new.since["best"] > Pause THEN {} ELSE {"FailedWaits"}) \cup
       (IF \A i \in Conditions : starts /\ to = Target(i) => rested(i) THEN {} ELSE {"FailedWaits"}) \cup
       \* It is only aside for a while, and never while it runs.
       (IF to = "next" => new.since["best"] <= Pause /\ (at = "best" => over)
        THEN {} ELSE {"BestComesBack"}) \cup
       (IF to # "none" THEN {} ELSE {"NeverIdle"})

Next ==
    \E holds \in SUBSET Conditions, event, other, moves, shut \in BOOLEAN,
       after \in {"nowhere", "x", "y"}, ends \in {"no", "done", "failed"} :
        /\ after = "x" => ended # "no" /\ at \in {"t1", "t2", "e", "y"}
        /\ after = "y" => ended # "no" /\ at = "x"
        /\ shut => Closes /\ at \notin Scored /\ after = "nowhere"
        \* Between two steps, another server can take over.
        /\ LET lost   == moves /\ ~SaveConditions
               over   == ended # "no" /\ ~shut
               had    == IF lost THEN [i \in Conditions |-> 0] ELSE left
               now    == [i \in Conditions |->
                            IF i \in holds THEN Linger + 1
                            ELSE IF had[i] = 0 \/ ~LingerAtAll THEN 0 ELSE had[i] - 1]
               was    == IF lost THEN {} ELSE {i \in served : now[i] > 0 \/ ~CountAgain}
               known  == {i \in Conditions : had[i] > 0}
               noted  == IF moves /\ ~SaveBusy THEN Nothing ELSE why
               busy   == IF noted \in Conditions /\ now[noted] = 0 /\ FreeAfter THEN Nothing ELSE noted
               fails  == ended = "failed" /\ after = "nowhere" /\ ~shut
               \* The state that failed, and the one whose sequence failed.
               rests(s) == fails /\ PauseFailed /\
                            \/ at = s /\ (s = "best" \/ RestAfterFailure)
                            \/ RestAfterFailure /\ busy \in Conditions /\ s = Target(busy)
               rest   == [s \in Failing |->
                            IF rests(s) THEN Pause
                            ELSE IF pause[s] = 0 \/ (moves /\ ~SaveFailed) THEN 0 ELSE pause[s] - 1]
               open   == other \/ at = "next"
               step   == Decide(known, was, busy, been, rest, holds, event, open, after, shut)
               by_event == event /\ at # "e"
               unnoted == {i \in holds \ known : \/ by_event /\ AfterEvent
                                                 \/ ~by_event /\ ~NoteHidden /\ step.why # i}
               \* The memory of the promises. A condition that starts as an event leads elsewhere
               \* starts one step later.
               ago    == [i \in Conditions |->
                            IF i \in holds THEN IF by_event /\ mind.ago[i] > Linger THEN Linger + 1 ELSE 0
                            ELSE IF mind.ago[i] > Linger THEN Linger + 1 ELSE mind.ago[i] + 1]
               stops(i) == i \notin holds /\ ago[i] > Linger
               for    == IF mind.for \in Conditions THEN IF stops(mind.for) THEN Nothing ELSE mind.for
                         ELSE mind.for
               done   == {i \in mind.served \cup (IF over /\ ended = "done" /\ after = "nowhere"
                                                  THEN {for} \cap Conditions ELSE {}) : ~stops(i)}
               since  == [s \in Failing |->
                            IF fails /\ (at = s \/ (for \in Conditions /\ s = Target(for))) THEN 1
                            ELSE IF mind.since[s] > Pause THEN Pause + 1 ELSE mind.since[s] + 1]
               new    == [ago |-> ago, served |-> done, for |-> for, been |-> mind.been, since |-> since]
               follow == step.starts /\ over /\ step.to = after /\ after # "nowhere"
           IN
           /\ at' = step.to
           /\ left' = [i \in Conditions |-> IF i \in unnoted THEN 0 ELSE now[i]]
           /\ served' = step.served
           /\ why' = step.why
           /\ been' = step.been
           /\ pause' = [s \in Failing |-> IF step.starts /\ step.to = s /\ KeepRetried THEN 0 ELSE rest[s]]
           /\ mind' = [new EXCEPT
                !.for = IF ~step.starts THEN @
                        ELSE IF follow THEN IF @ \in Conditions THEN @ ELSE Reaction
                        ELSE IF step.to = "e" THEN Reaction
                        ELSE IF step.to = "t1" THEN 1 ELSE IF step.to = "t2" THEN 2 ELSE Nothing,
                !.been = IF ~step.starts THEN @
                         ELSE IF follow /\ for \notin Conditions THEN @ \cup {step.to}
                         ELSE IF step.to = "e" THEN {"e"} ELSE {},
                \* Tried again, for want of anything else: that failure is over.
                !.since = [s \in Failing |-> IF step.starts /\ step.to = s THEN Pause + 1 ELSE @[s]]]
           /\ broken' = Checks(new, holds, event /\ at # "e", open, after, shut, step.to, step.starts)
           /\ ended' = IF step.to = "none" THEN "no" ELSE ends

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
ReactionEnds   == "ReactionEnds" \notin broken
InOrder        == "InOrder" \notin broken
RisingWins     == "RisingWins" \notin broken
NeverStuck     == "NeverStuck" \notin broken
OncePerRise    == "OncePerRise" \notin broken
EndIsFollowed  == "EndIsFollowed" \notin broken
NeverForgotten == "NeverForgotten" \notin broken
NoFlash        == "NoFlash" \notin broken
NoRing         == "NoRing" \notin broken
FailedWaits    == "FailedWaits" \notin broken
BestComesBack  == "BestComesBack" \notin broken
NeverIdle      == "NeverIdle" \notin broken

\* While both conditions hold and nothing else happens or closes, each of them gets its turn, if tasks end
\* and no sequence goes round.
Steady ==
    /\ mind'.ago = [i \in Conditions |-> 0] /\ at' # "e" /\ ended' # "failed"
    /\ at = "y" => at' # "x"
    /\ at \notin Scored /\ ended = "no" => at' = at
Fair      == Spec /\ WF_vars(Next)
EveryTurn == ([]<>(ended = "done")) => <>(served = Conditions)
=============================================================================
